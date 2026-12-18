// buf-plugin-nexgen checks that published Nexus names remain in a protobuf contract.
package main

import (
	"context"
	"fmt"

	"buf.build/go/bufplugin/check"
	"buf.build/go/bufplugin/descriptor"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
	"google.golang.org/protobuf/reflect/protoregistry"
	"google.golang.org/protobuf/types/dynamicpb"
)

const ruleID = "NEXUS_OPERATION_NAME_NO_DELETE"

// Keep these in the same order as the generator's resolver in src/protobuf.rs.
var (
	serviceAnnotations   = [2]protoreflect.FullName{"nexusannotations.v1.service", "nexus.v1.service"}
	operationAnnotations = [2]protoreflect.FullName{"nexusannotations.v1.operation", "nexus.v1.operation"}
)

type operationName struct {
	service   string
	operation string
}

type contract struct {
	files      map[string]struct{}
	operations map[operationName]protoreflect.MethodDescriptor
}

func main() {
	check.Main(&check.Spec{Rules: []*check.RuleSpec{{
		ID:      ruleID,
		Purpose: "Checks that published Nexus service and operation names are preserved.",
		Type:    check.RuleTypeBreaking,
		Handler: check.RuleHandlerFunc(checkNames),
	}}})
}

func checkNames(_ context.Context, writer check.ResponseWriter, request check.Request) error {
	current, err := readContract(request.FileDescriptors())
	if err != nil {
		return fmt.Errorf("read current Nexus contract: %w", err)
	}
	previous, err := readContract(request.AgainstFileDescriptors())
	if err != nil {
		return fmt.Errorf("read previous Nexus contract: %w", err)
	}

	for name, method := range previous.operations {
		if _, exists := current.operations[name]; exists {
			continue
		}
		annotation := []check.AddAnnotationOption{
			check.WithAgainstDescriptor(method),
			check.WithMessagef("Published Nexus operation %s/%s was removed.", name.service, name.operation),
		}
		fileName := method.ParentFile().Path()
		if _, exists := current.files[fileName]; exists {
			annotation = append(annotation, check.WithFileName(fileName))
		}
		writer.AddAnnotation(annotation...)
	}
	return nil
}

func readContract(files []descriptor.FileDescriptor) (contract, error) {
	extensions := make(map[protoreflect.FullName]protoreflect.ExtensionDescriptor)
	for _, file := range files {
		declarations := file.ProtoreflectFileDescriptor().Extensions()
		for i := 0; i < declarations.Len(); i++ {
			extension := declarations.Get(i)
			extensions[extension.FullName()] = extension
		}
	}

	result := contract{
		files:      make(map[string]struct{}),
		operations: make(map[operationName]protoreflect.MethodDescriptor),
	}
	for _, file := range files {
		if file.IsImport() {
			continue
		}
		fileDescriptor := file.ProtoreflectFileDescriptor()
		result.files[fileDescriptor.Path()] = struct{}{}
		services := fileDescriptor.Services()
		for i := 0; i < services.Len(); i++ {
			service := services.Get(i)
			serviceName, err := wireName(extensions, service.Options(), serviceAnnotations, string(service.FullName()))
			if err != nil {
				return contract{}, fmt.Errorf("resolve %s: %w", service.FullName(), err)
			}
			methods := service.Methods()
			for j := 0; j < methods.Len(); j++ {
				method := methods.Get(j)
				if method.IsStreamingClient() || method.IsStreamingServer() {
					continue
				}
				name, err := wireName(extensions, method.Options(), operationAnnotations, string(method.Name()))
				if err != nil {
					return contract{}, fmt.Errorf("resolve %s: %w", method.FullName(), err)
				}
				result.operations[operationName{service: serviceName, operation: name}] = method
			}
		}
	}
	return result, nil
}

func wireName(
	extensions map[protoreflect.FullName]protoreflect.ExtensionDescriptor,
	options proto.Message,
	candidates [2]protoreflect.FullName,
	fallback string,
) (string, error) {
	for _, name := range candidates {
		declaration, exists := extensions[name]
		if !exists || declaration.ContainingMessage().FullName() != options.ProtoReflect().Descriptor().FullName() {
			continue
		}
		if declaration.Kind() != protoreflect.MessageKind || declaration.IsList() {
			continue
		}
		field := declaration.Message().Fields().ByName("name")
		if field == nil || field.Kind() != protoreflect.StringKind || field.IsList() {
			continue
		}

		// Buf supplies custom options in the descriptor bytes. Decode against
		// the extension from this snapshot to read the option value.
		extension := dynamicpb.NewExtensionType(declaration)
		var registry protoregistry.Types
		if err := registry.RegisterExtension(extension); err != nil {
			return "", err
		}
		encoded, err := proto.Marshal(options)
		if err != nil {
			return "", err
		}
		decoded := dynamicpb.NewMessage(declaration.ContainingMessage())
		if err := (proto.UnmarshalOptions{Resolver: &registry}).Unmarshal(encoded, decoded); err != nil {
			return "", err
		}
		typed := extension.TypeDescriptor()
		if decoded.Has(typed) {
			if value := decoded.Get(typed).Message().Get(field).String(); value != "" {
				return value, nil
			}
		}
	}
	return fallback, nil
}
