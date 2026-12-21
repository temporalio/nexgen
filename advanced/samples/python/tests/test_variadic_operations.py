from __future__ import annotations

from unittest.mock import AsyncMock, Mock

import pytest
from temporalio import workflow

from wit.variadic_operations import submit_batch, submit_tags
from wit.variadic_operations.models import BatchRequest, Entry, TagsRequest


async def test_workflow_variadic_operations_pack_request_lists(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    start = AsyncMock()
    monkeypatch.setattr(
        workflow, "create_nexus_client", Mock(return_value=Mock(start_operation=start))
    )

    _ = await submit_batch(Entry(value="first"), Entry(value="second"), label="batch")
    assert start.call_args.kwargs["input"] == BatchRequest(
        label="batch", entries=[Entry(value="first"), Entry(value="second")]
    )

    _ = await submit_tags("one", "two")
    assert start.call_args.kwargs["input"] == TagsRequest(tags=["one", "two"])

    _ = await submit_tags()
    assert start.call_args.kwargs["input"] == TagsRequest(tags=[])
