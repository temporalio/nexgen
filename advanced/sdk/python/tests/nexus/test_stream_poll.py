import asyncio
from datetime import timedelta
from unittest.mock import Mock

import pytest

import temporalio.api.streamservice.v1
import temporalio.client
import temporalio.nexus.system.stream_service
import temporalio.nexus.system.stream_service.client
import temporalio.service
from tests.helpers.streams import FaultStore, answers, raises


@pytest.fixture
def stream() -> tuple[
    temporalio.nexus.system.stream_service.client.Stream[int], FaultStore
]:
    store = FaultStore()
    store.faults["read_records"].extend(
        [
            answers(temporalio.api.streamservice.v1.ReadRecordsResponse()),
            raises(AssertionError("A second read started before cancellation")),
        ]
    )
    client = temporalio.client.Client(
        Mock(spec=temporalio.service.ServiceClient),
        stream_config=temporalio.client.StreamConfig([store]),
    )
    ref = temporalio.nexus.system.stream_service.StreamRef[int](id="s")
    return client.get_stream(ref), store


@pytest.mark.parametrize("change_page", [False, True])
async def test_page_poll_allows_cancellation_before_the_next_request(
    stream: tuple[
        temporalio.nexus.system.stream_service.client.Stream[int], FaultStore
    ],
    change_page: bool,
) -> None:
    handle, store = stream
    pages = handle.read_pages(wait=timedelta(seconds=1))
    page = await anext(pages)
    if change_page:
        page.records.append(
            temporalio.nexus.system.stream_service.StreamRecord(body=1, offset=b"local")
        )
    with pytest.raises(TimeoutError):
        async with asyncio.timeout(0):
            await anext(pages)
    assert len(store.calls) == 1


async def test_item_poll_allows_cancellation_after_an_immediate_empty_page(
    stream: tuple[
        temporalio.nexus.system.stream_service.client.Stream[int], FaultStore
    ],
) -> None:
    handle, store = stream
    items = handle.read(wait=timedelta(seconds=1))
    with pytest.raises(TimeoutError):
        async with asyncio.timeout(0):
            await anext(items)
    assert len(store.calls) == 1
