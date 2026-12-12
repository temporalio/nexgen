//go:build integration

package protobuf_test

import (
	"context"
	"os/exec"
	"testing"
	"time"

	"github.com/nexus-rpc/sdk-go/nexus"
	enumspb "go.temporal.io/api/enums/v1"
	"go.temporal.io/sdk/advanced/samples/go/protobuf/bindings"
	messagesv1 "go.temporal.io/sdk/advanced/samples/go/protobuf/messages/v1"
	"go.temporal.io/sdk/client"
	"go.temporal.io/sdk/testsuite"
	"go.temporal.io/sdk/worker"
	"go.temporal.io/sdk/workflow"
)

const (
	endpoint = "approvals"
	revision = 9_007_199_254_740_993
)

var _ nexus.OperationReference[
	*messagesv1.GetApprovalStatusRequest,
	*messagesv1.GetApprovalStatusResponse,
] = bindings.ApprovalService.GetApprovalStatus

func approvalWorkflow(ctx workflow.Context, id string) (*messagesv1.GetApprovalStatusResponse, error) {
	service := bindings.ApprovalService
	nexusClient := workflow.NewNexusClient(endpoint, service.ServiceName)
	input := &messagesv1.GetApprovalStatusRequest{ApprovalId: id}
	var response messagesv1.GetApprovalStatusResponse
	err := nexusClient.ExecuteOperation(ctx, service.GetApprovalStatus, input, workflow.NexusOperationOptions{
		ScheduleToCloseTimeout: 10 * time.Second,
	}).Get(ctx, &response)
	return &response, err
}

func TestApprovalNexusRoundTrip(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
	defer cancel()

	cli, err := exec.LookPath("temporal")
	if err != nil {
		t.Fatal(err)
	}
	server, err := testsuite.StartDevServer(ctx, testsuite.DevServerOptions{ExistingPath: cli})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := server.Stop(); err != nil {
			t.Error(err)
		}
	})
	temporalClient := server.Client()
	create := exec.CommandContext(ctx, cli, "--address", server.FrontendHostPort(),
		"operator", "nexus", "endpoint", "create", "--name", endpoint,
		"--target-namespace", "default", "--target-task-queue", endpoint)
	if output, err := create.CombinedOutput(); err != nil {
		t.Fatalf("create Nexus endpoint: %v: %s", err, output)
	}

	service := nexus.NewService(bindings.ApprovalService.ServiceName)
	operation := nexus.NewSyncOperation(
		bindings.ApprovalService.GetApprovalStatus.Name(),
		func(_ context.Context, request *messagesv1.GetApprovalStatusRequest, _ nexus.StartOperationOptions) (*messagesv1.GetApprovalStatusResponse, error) {
			return &messagesv1.GetApprovalStatusResponse{ApprovalId: request.GetApprovalId(), Revision: revision}, nil
		},
	)
	if err := service.Register(operation); err != nil {
		t.Fatal(err)
	}
	w := worker.New(temporalClient, endpoint, worker.Options{})
	w.RegisterWorkflow(approvalWorkflow)
	w.RegisterNexusService(service)
	if err := w.Start(); err != nil {
		t.Fatal(err)
	}
	defer w.Stop()

	run, err := temporalClient.ExecuteWorkflow(ctx, client.StartWorkflowOptions{
		TaskQueue: endpoint,
	}, approvalWorkflow, "approval-42")
	if err != nil {
		t.Fatal(err)
	}
	var response messagesv1.GetApprovalStatusResponse
	if err := run.Get(ctx, &response); err != nil {
		t.Fatal(err)
	}
	if response.GetApprovalId() != "approval-42" || response.GetRevision() != revision {
		t.Fatalf("unexpected response %s", &response)
	}

	history := temporalClient.GetWorkflowHistory(
		ctx, run.GetID(), run.GetRunID(), false, enumspb.HISTORY_EVENT_FILTER_TYPE_ALL_EVENT,
	)
	var requestType, responseType string
	for history.HasNext() {
		event, err := history.Next()
		if err != nil {
			t.Fatal(err)
		}
		if scheduled := event.GetNexusOperationScheduledEventAttributes(); scheduled != nil {
			metadata := scheduled.GetInput().GetMetadata()
			if string(metadata["encoding"]) != "json/protobuf" {
				t.Fatalf("unexpected request encoding %q", metadata["encoding"])
			}
			requestType = string(metadata["messageType"])
		}
		if completed := event.GetNexusOperationCompletedEventAttributes(); completed != nil {
			metadata := completed.GetResult().GetMetadata()
			if string(metadata["encoding"]) != "json/protobuf" {
				t.Fatalf("unexpected response encoding %q", metadata["encoding"])
			}
			responseType = string(metadata["messageType"])
		}
	}
	if requestType != "messages.v1.GetApprovalStatusRequest" || responseType != "messages.v1.GetApprovalStatusResponse" {
		t.Fatalf("unexpected Nexus payload types %q, %q", requestType, responseType)
	}
	t.Logf("received approval %q with exact int64 revision %d via %s → %s", response.GetApprovalId(), revision, requestType, responseType)
}
