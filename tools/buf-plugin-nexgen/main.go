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

type operationName struct {
	service   string
	operation string
}

type contract struct {
	files      map[string]struct{}
	operations map[operationName]protoreflect.MethodDescriptor
}

type nameAnnotation struct {
	extension protoreflect.ExtensionTypeDescriptor
	field     protoreflect.FieldDescriptor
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

	var registry protoregistry.Types
	serviceAnnotation, err := registerNameAnnotation(&registry, extensions["nexusannotations.v1.service"], "google.protobuf.ServiceOptions")
	if err != nil {
		return contract{}, err
	}
	operationAnnotation, err := registerNameAnnotation(&registry, extensions["nexusannotations.v1.operation"], "google.protobuf.MethodOptions")
	if err != nil {
		return contract{}, err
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
			serviceName, err := wireName(&registry, service.Options(), serviceAnnotation, string(service.FullName()))
			if err != nil {
				return contract{}, fmt.Errorf("resolve %s: %w", service.FullName(), err)
			}
			methods := service.Methods()
			for j := 0; j < methods.Len(); j++ {
				method := methods.Get(j)
				if method.IsStreamingClient() || method.IsStreamingServer() {
					continue
				}
				name, err := wireName(&registry, method.Options(), operationAnnotation, string(method.Name()))
				if err != nil {
					return contract{}, fmt.Errorf("resolve %s: %w", method.FullName(), err)
				}
				result.operations[operationName{service: serviceName, operation: name}] = method
			}
		}
	}
	return result, nil
}

func registerNameAnnotation(
	registry *protoregistry.Types,
	declaration protoreflect.ExtensionDescriptor,
	extendee protoreflect.FullName,
) (*nameAnnotation, error) {
	if declaration == nil || declaration.ContainingMessage().FullName() != extendee {
		return nil, nil
	}
	if declaration.Kind() != protoreflect.MessageKind || declaration.IsList() {
		return nil, nil
	}
	field := declaration.Message().Fields().ByName("name")
	if field == nil || field.Kind() != protoreflect.StringKind || field.IsList() {
		return nil, nil
	}

	extension := dynamicpb.NewExtensionType(declaration)
	if err := registry.RegisterExtension(extension); err != nil {
		return nil, fmt.Errorf("register %s: %w", declaration.FullName(), err)
	}
	return &nameAnnotation{extension: extension.TypeDescriptor(), field: field}, nil
}

func wireName(registry *protoregistry.Types, options proto.Message, annotation *nameAnnotation, fallback string) (string, error) {
	if annotation == nil {
		return fallback, nil
	}

	// Decode Buf's custom option bytes using the schema's extension declaration.
	encoded, err := proto.Marshal(options)
	if err != nil {
		return "", err
	}
	decoded := dynamicpb.NewMessage(annotation.extension.ContainingMessage())
	if err := (proto.UnmarshalOptions{Resolver: registry}).Unmarshal(encoded, decoded); err != nil {
		return "", err
	}
	if decoded.Has(annotation.extension) {
		if value := decoded.Get(annotation.extension).Message().Get(annotation.field).String(); value != "" {
			return value, nil
		}
	}
	return fallback, nil
}
