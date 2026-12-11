from __future__ import annotations

import collections.abc
import datetime
import inspect
import typing
from collections.abc import Generator

import pytest
import temporalio.client
from temporalio import workflow
from typing_extensions import override

import temporal_support
from wit.event_log.client import EventLogServiceClientExtension
from wit.event_log.models import AppendEventsRequest, FlushLogRequest, FlushLogResponse
from wit.event_log.services import EventLogService
from wit.event_log.workflow import get_event_log

_NexusServiceT = typing.TypeVar("_NexusServiceT")

FLUSHED = FlushLogResponse(last_sequence=2)


class WorkflowHandle:
    def __await__(self) -> Generator[object, None, FlushLogResponse]:
        async def result() -> FlushLogResponse:
            return FLUSHED

        return result().__await__()


class WorkflowNexusClient:
    def __init__(self, *, service: str, endpoint: str) -> None:
        self.service: str = service
        self.endpoint: str = endpoint
        self.started: list[tuple[str, FlushLogRequest]] = []

    async def start_operation(
        self,
        *,
        operation: str,
        input: FlushLogRequest,
        output_type: type[FlushLogResponse],
    ) -> WorkflowHandle:
        assert output_type is FlushLogResponse
        self.started.append((operation, input))
        return WorkflowHandle()


class ClientHandle:
    async def result(self) -> FlushLogResponse:
        return FLUSHED


class ClientNexusClient:
    def __init__(self) -> None:
        self.started: list[tuple[object, object]] = []

    async def start_operation(
        self,
        operation: object,
        arg: object,
        *,
        id: str,
        rpc_metadata: collections.abc.Mapping[str, str | bytes],
        rpc_timeout: datetime.timedelta | None,
    ) -> ClientHandle:
        assert id
        assert rpc_metadata == {}
        assert rpc_timeout is None
        self.started.append((operation, arg))
        return ClientHandle()


class Client(EventLogServiceClientExtension):
    def __init__(self) -> None:
        self.nexus_client: ClientNexusClient = ClientNexusClient()
        self.bindings: list[tuple[object, str]] = []

    @override
    def create_nexus_client(
        self,
        service: type[_NexusServiceT] | str,
        endpoint: str,
    ) -> temporalio.client.NexusClient[_NexusServiceT]:
        self.bindings.append((service, endpoint))
        nexus_client: typing.Any = self.nexus_client
        return nexus_client


@pytest.fixture(autouse=True)
def unsent_appends() -> Generator[None, None, None]:
    _ = temporal_support.take_unsent_appends()
    yield
    _ = temporal_support.take_unsent_appends()


@pytest.fixture
def workflow_clients(monkeypatch: pytest.MonkeyPatch) -> list[WorkflowNexusClient]:
    clients: list[WorkflowNexusClient] = []

    def create_client(*, service: str, endpoint: str) -> WorkflowNexusClient:
        client = WorkflowNexusClient(service=service, endpoint=endpoint)
        clients.append(client)
        return client

    monkeypatch.setattr(workflow, "create_nexus_client", create_client)
    return clients


def test_a_workflow_append_hands_its_request_to_the_helper_in_call_order(
    workflow_clients: list[WorkflowNexusClient],
) -> None:
    log = get_event_log(log_id="log-1")
    assert not inspect.iscoroutinefunction(log.append)

    log.append("first", "second")
    log.append("third")

    appends = temporal_support.take_unsent_appends()
    assert [request for _, request in appends] == [
        AppendEventsRequest(log_id="log-1", events=["first", "second"]),
        AppendEventsRequest(log_id="log-1", events=["third"]),
    ]
    assert [client for client, _ in appends] == workflow_clients
    for client in workflow_clients:
        assert (client.service, client.endpoint) == ("EventLogService", "event-log")
        assert client.started == []


async def test_a_workflow_flush_waits_for_its_operation(
    workflow_clients: list[WorkflowNexusClient],
) -> None:
    log = get_event_log(log_id="log-1")

    assert await log.flush() == FLUSHED

    [client] = workflow_clients
    assert client.started == [("FlushLog", FlushLogRequest(log_id="log-1"))]
    assert temporal_support.take_unsent_appends() == []


def test_a_client_append_hands_its_request_and_its_nexus_client_to_the_helper() -> None:
    client = Client()
    log = client.get_event_log(log_id="log-1")
    assert not inspect.iscoroutinefunction(log.append)
    # The helper makes the call later, so the method takes no RPC options.
    assert list(inspect.signature(log.append).parameters) == ["events"]

    log.append("first", "second")

    assert temporal_support.take_unsent_appends() == [
        (
            client.nexus_client,
            AppendEventsRequest(log_id="log-1", events=["first", "second"]),
        )
    ]
    assert client.nexus_client.started == []
    assert client.bindings == [(EventLogService, "event-log")]


async def test_a_client_flush_waits_for_its_operation() -> None:
    client = Client()
    log = client.get_event_log(log_id="log-1")

    assert await log.flush() == FLUSHED

    assert client.nexus_client.started == [
        (EventLogService.flush_log, FlushLogRequest(log_id="log-1"))
    ]
    assert temporal_support.take_unsent_appends() == []
