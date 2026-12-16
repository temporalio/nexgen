//go:build integration

package protobuf_test

import (
	"context"
	"os/exec"
	"slices"
	"testing"
	"time"

	"github.com/nexus-rpc/sdk-go/nexus"
	enumspb "go.temporal.io/api/enums/v1"
	"go.temporal.io/sdk/client"
	"go.temporal.io/sdk/testsuite"
	"go.temporal.io/sdk/worker"
	"go.temporal.io/sdk/workflow"
	"samples/go/protobuf/approvals/v1/nexus"
	messagesv1 "samples/go/protobuf/messages/v1"
)

const (
	endpoint = "approvals"
	revision = 9_007_199_254_740_993
)

var _ nexus.OperationReference[
	*messagesv1.GetApprovalStatusRequest,
	*messagesv1.GetApprovalStatusResponse,
] = approvalsnexus.ApprovalService.GetApprovalStatus

var _ nexus.OperationReference[
	*messagesv1.ListApprovalEventsRequest,
	*messagesv1.ListApprovalEventsResponse,
] = approvalsnexus.ApprovalAuditService.ListApprovalEvents

type approvalResult struct {
	Status *messagesv1.GetApprovalStatusResponse
	Audit  *messagesv1.ListApprovalEventsResponse
}

func approvalWorkflow(ctx workflow.Context, id string) (*approvalResult, error) {
	options := workflow.NexusOperationOptions{ScheduleToCloseTimeout: 10 * time.Second}
	service := approvalsnexus.ApprovalService
	approvals := workflow.NewNexusClient(endpoint, service.ServiceName)
	var status messagesv1.GetApprovalStatusResponse
	if err := approvals.ExecuteOperation(ctx, service.GetApprovalStatus,
		&messagesv1.GetApprovalStatusRequest{ApprovalId: id}, options).Get(ctx, &status); err != nil {
		return nil, err
	}

	auditService := approvalsnexus.ApprovalAuditService
	audit := workflow.NewNexusClient(endpoint, auditService.ServiceName)
	var events messagesv1.ListApprovalEventsResponse
	if err := audit.ExecuteOperation(ctx, auditService.ListApprovalEvents,
		&messagesv1.ListApprovalEventsRequest{ApprovalId: id}, options).Get(ctx, &events); err != nil {
		return nil, err
	}
	return &approvalResult{Status: &status, Audit: &events}, nil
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

	service := nexus.NewService(approvalsnexus.ApprovalService.ServiceName)
	operation := nexus.NewSyncOperation(
		approvalsnexus.ApprovalService.GetApprovalStatus.Name(),
		func(_ context.Context, request *messagesv1.GetApprovalStatusRequest, _ nexus.StartOperationOptions) (*messagesv1.GetApprovalStatusResponse, error) {
			return &messagesv1.GetApprovalStatusResponse{ApprovalId: request.GetApprovalId(), Revision: revision}, nil
		},
	)
	if err := service.Register(operation); err != nil {
		t.Fatal(err)
	}

	auditService := nexus.NewService(approvalsnexus.ApprovalAuditService.ServiceName)
	listEvents := nexus.NewSyncOperation(
		approvalsnexus.ApprovalAuditService.ListApprovalEvents.Name(),
		func(_ context.Context, request *messagesv1.ListApprovalEventsRequest, _ nexus.StartOperationOptions) (*messagesv1.ListApprovalEventsResponse, error) {
			return &messagesv1.ListApprovalEventsResponse{
				ApprovalId: request.GetApprovalId(),
				Events: []*messagesv1.ApprovalEvent{
					{Action: "submitted", Revision: revision - 1},
					{Action: "approved", Revision: revision},
				},
			}, nil
		},
	)
	if err := auditService.Register(listEvents); err != nil {
		t.Fatal(err)
	}
	w := worker.New(temporalClient, endpoint, worker.Options{})
	w.RegisterWorkflow(approvalWorkflow)
	w.RegisterNexusService(service)
	w.RegisterNexusService(auditService)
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
	var response approvalResult
	if err := run.Get(ctx, &response); err != nil {
		t.Fatal(err)
	}
	if response.Status.GetApprovalId() != "approval-42" || response.Status.GetRevision() != revision {
		t.Fatalf("unexpected approval status %v", response.Status)
	}
	events := response.Audit.GetEvents()
	if response.Audit.GetApprovalId() != "approval-42" || len(events) != 2 ||
		events[0].GetAction() != "submitted" || events[0].GetRevision() != revision-1 ||
		events[1].GetAction() != "approved" || events[1].GetRevision() != revision {
		t.Fatalf("unexpected approval events %v", response.Audit)
	}

	history := temporalClient.GetWorkflowHistory(
		ctx, run.GetID(), run.GetRunID(), false, enumspb.HISTORY_EVENT_FILTER_TYPE_ALL_EVENT,
	)
	type scheduledOperation struct {
		service, operation, requestType string
	}
	var scheduledOperations []scheduledOperation
	var responseTypes []string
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
			scheduledOperations = append(scheduledOperations, scheduledOperation{
				service: scheduled.GetService(), operation: scheduled.GetOperation(),
				requestType: string(metadata["messageType"]),
			})
		}
		if completed := event.GetNexusOperationCompletedEventAttributes(); completed != nil {
			metadata := completed.GetResult().GetMetadata()
			if string(metadata["encoding"]) != "json/protobuf" {
				t.Fatalf("unexpected response encoding %q", metadata["encoding"])
			}
			responseTypes = append(responseTypes, string(metadata["messageType"]))
		}
	}
	wantOperations := []scheduledOperation{
		{service: "approvals.v1.ApprovalService", operation: "GetApprovalStatus", requestType: "messages.v1.GetApprovalStatusRequest"},
		{service: "approvals.v1.ApprovalAuditService", operation: "ListApprovalEvents", requestType: "messages.v1.ListApprovalEventsRequest"},
	}
	if !slices.Equal(scheduledOperations, wantOperations) {
		t.Fatalf("scheduled Nexus operations %+v, want %+v", scheduledOperations, wantOperations)
	}
	wantResponseTypes := []string{
		"messages.v1.GetApprovalStatusResponse",
		"messages.v1.ListApprovalEventsResponse",
	}
	if !slices.Equal(responseTypes, wantResponseTypes) {
		t.Fatalf("Nexus response types %q, want %q", responseTypes, wantResponseTypes)
	}
	t.Logf("received approval %q at revision %d and %d audit events from two generated Nexus services",
		response.Status.GetApprovalId(), response.Status.GetRevision(), len(events))
}
