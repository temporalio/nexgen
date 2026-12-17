package taggingnexus

import (
	"reflect"
	"testing"
)

// These declarations compile only when generation omitted the services.
var (
	EmptyProfileService = struct{}{}
	InternalService     = struct{}{}
	UntaggedService     = struct{}{}
)

func TestTaggedBindings(t *testing.T) {
	if got := ApprovalService.ServiceName; got != "published-approvals" {
		t.Fatalf("ApprovalService name = %q", got)
	}
	if got := ApprovalService.GetApprovalStatus.Name(); got != "read-approval" {
		t.Fatalf("GetApprovalStatus name = %q", got)
	}
	if fields := reflect.TypeOf(ApprovalService).NumField(); fields != 2 {
		t.Fatalf("ApprovalService has %d fields, want its name and one operation", fields)
	}
	if got := AuditService.ServiceName; got != "tagging.v1.AuditService" {
		t.Fatalf("AuditService name = %q", got)
	}
	if got := AuditService.ListApprovalEvents.Name(); got != "ListApprovalEvents" {
		t.Fatalf("ListApprovalEvents name = %q", got)
	}
}
