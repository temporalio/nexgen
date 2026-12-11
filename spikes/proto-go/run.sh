#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"
repo_root=$(cd ../.. && pwd)
target_dir="$repo_root/target"
demo_dir="$target_dir/proto-go-spike"
mkdir -p "$demo_dir"

cargo build --locked --manifest-path "$repo_root/Cargo.toml" --target-dir "$target_dir" \
  --features advanced --bin protoc-gen-nexgen
go build -mod=readonly -o "$demo_dir/protoc-gen-go" google.golang.org/protobuf/cmd/protoc-gen-go

protoc -I proto \
  --plugin="protoc-gen-go=$demo_dir/protoc-gen-go" \
  --plugin="protoc-gen-nexgen=$target_dir/debug/protoc-gen-nexgen" \
  --go_out=. --go_opt=module=example.com/nexgen-go-spike \
  --nexgen_out=. --nexgen_opt=lang=go \
  proto/approvals/v1/approval.proto proto/messages/v1/approval_messages.proto

# An explicit wire name changes routing while preserving the Go identifier.
protoc -I testdata -I proto \
  --plugin="protoc-gen-nexgen=$target_dir/debug/protoc-gen-nexgen" \
  --nexgen_out="$demo_dir" --nexgen_opt=lang=go service_name.proto
annotated_binding="$demo_dir/bindings/service_name_nexus.pb.go"
grep -Fq 'var ApprovalService = struct {' "$annotated_binding"
grep -Fq 'ServiceName: "custom.approvals.v1.ApprovalService",' "$annotated_binding"
grep -Fq 'ServiceName: "ApprovalService",' bindings/approval_nexus.pb.go

port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
address="127.0.0.1:$port"
server_log="$demo_dir/temporal-$port.log"
temporal server start-dev --headless --ip 127.0.0.1 --port "$port" > "$server_log" 2>&1 &
server_pid=$!
trap 'kill "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true' EXIT

for attempt in {1..20}; do
  if temporal --address "$address" --command-timeout 1s operator cluster health > /dev/null 2>&1; then
    break
  fi
  if ! kill -0 "$server_pid" 2>/dev/null || [[ "$attempt" == 20 ]]; then
    cat "$server_log" >&2
    exit 1
  fi
  sleep 0.25
done
temporal --address "$address" operator nexus endpoint create --name approval-spike \
  --target-namespace default --target-task-queue approval-spike

NEXGEN_SPIKE_ADDRESS="$address" go test -mod=readonly -count=1 -v . ./bindings ./messages/... ./approvals/...
