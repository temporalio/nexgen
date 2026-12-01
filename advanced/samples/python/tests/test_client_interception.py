from __future__ import annotations

from collections.abc import Mapping
from datetime import timedelta
from typing import Any, TypeVar, cast

import pytest
from typing_extensions import assert_type, override

from wit.client_interception import models
from wit.client_interception.client._system_nexus_interceptor import (
    _execute_system_nexus_operation,
    _SystemNexusClientOutboundInterceptorBase,
    _SystemNexusClientOutboundInterceptorTerminal,
)

_OutputT = TypeVar("_OutputT")


class RecordingTerminal(
    _SystemNexusClientOutboundInterceptorTerminal,
    _SystemNexusClientOutboundInterceptorBase,
):
    def __init__(self, response: object) -> None:
        self.response: object = response
        self.request_ids: list[str] = []
        self.calls: list[
            tuple[
                str,
                str,
                object,
                type[Any],
                Mapping[str, str | bytes] | None,
                timedelta | None,
            ]
        ] = []

    @override
    def _next_system_nexus_interceptor(
        self,
    ) -> _SystemNexusClientOutboundInterceptorBase:
        raise AssertionError("The terminal must execute directly")

    @override
    async def _execute_system_nexus_operation(
        self,
        *,
        service: str,
        operation: str,
        request: object,
        request_id: str,
        output_type: type[_OutputT],
        rpc_metadata: Mapping[str, str | bytes] | None,
        rpc_timeout: timedelta | None,
    ) -> _OutputT:
        self.request_ids.append(request_id)
        self.calls.append(
            (service, operation, request, output_type, rpc_metadata, rpc_timeout)
        )
        if isinstance(self.response, Exception):
            raise self.response
        return cast(_OutputT, self.response)


class Forwarder(_SystemNexusClientOutboundInterceptorBase):
    def __init__(self, next: _SystemNexusClientOutboundInterceptorBase) -> None:
        self.next: _SystemNexusClientOutboundInterceptorBase = next

    @override
    def _next_system_nexus_interceptor(
        self,
    ) -> _SystemNexusClientOutboundInterceptorBase:
        return self.next


class MessageInterceptor(Forwarder):
    @override
    async def send(
        self,
        request: models.Message,
        *,
        request_id: str,
        rpc_metadata: Mapping[str, str | bytes] | None = None,
        rpc_timeout: timedelta | None = None,
    ) -> models.Message:
        response = await super().send(
            models.Message(value=request.value + " intercepted"),
            request_id=request_id,
            rpc_metadata=rpc_metadata,
            rpc_timeout=rpc_timeout,
        )
        return models.Message(value=response.value + " intercepted")


async def test_client_intercepts_typed_request_and_response() -> None:
    terminal = RecordingTerminal(models.Message(value="response"))
    interceptor = MessageInterceptor(Forwarder(terminal))
    metadata = {"authorization": "value", "binary": b"value"}
    timeout = timedelta(seconds=3)
    response = await _execute_system_nexus_operation(
        interceptor,
        service="Messages",
        operation="Send",
        request=models.Message(value="request"),
        request_id="send-id",
        output_type=models.Message,
        rpc_metadata=metadata,
        rpc_timeout=timeout,
    )

    _ = assert_type(response, models.Message)
    assert response == models.Message(value="response intercepted")
    assert terminal.request_ids == ["send-id"]
    assert terminal.calls == [
        (
            "Messages",
            "Send",
            models.Message(value="request intercepted"),
            models.Message,
            metadata,
            timeout,
        )
    ]


async def test_client_preserves_generic_response_type() -> None:
    request = models.Envelope(value=123)
    response = models.Envelope(value="response")
    terminal = RecordingTerminal(response)
    result = await _execute_system_nexus_operation(
        Forwarder(terminal),
        service="Messages",
        operation="Echo",
        request=request,
        request_id="echo-id",
        output_type=models.Envelope[str],
    )

    _ = assert_type(result, models.Envelope[str])
    assert result is response
    assert terminal.calls == [
        ("Messages", "Echo", request, models.Envelope[str], None, None)
    ]

    _ = await terminal.echo(request, request_id="default-type")
    assert terminal.calls[-1][3] is models.Envelope
    assert terminal.request_ids == ["echo-id", "default-type"]


async def test_client_supports_void_operations() -> None:
    terminal = RecordingTerminal(None)
    request = models.Message(value="clear")
    result = await _execute_system_nexus_operation(
        Forwarder(terminal),
        service="Messages",
        operation="Clear",
        request=request,
        request_id="clear-id",
        output_type=type(None),
    )
    assert_type(result, None)
    assert result is None
    assert terminal.calls == [("Messages", "Clear", request, type(None), None, None)]


@pytest.mark.parametrize(
    ("service", "operation"), [("unknown", "Send"), ("Messages", "unknown")]
)
async def test_client_rejects_unknown_operations(service: str, operation: str) -> None:
    terminal = RecordingTerminal(None)
    with pytest.raises(ValueError, match=f"{service}/{operation}"):
        _ = await _execute_system_nexus_operation(
            terminal,
            service=service,
            operation=operation,
            request=None,
            request_id="unknown",
            output_type=type(None),
        )
    assert terminal.calls == []


async def test_client_propagates_execution_failure() -> None:
    failure = RuntimeError("execution failed")
    terminal = RecordingTerminal(failure)
    with pytest.raises(RuntimeError) as exc:
        _ = await Forwarder(terminal).send(
            models.Message(value="request"), request_id="failure"
        )
    assert exc.value is failure
