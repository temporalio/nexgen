"""Poll helpers for the Python samples."""

import dataclasses
import typing


# The generated models import this package, so these helpers avoid importing them at runtime.
def next_page_request(_request: typing.Any, response: typing.Any) -> typing.Any:
    return response.next


def next_read_request(request: typing.Any, response: typing.Any) -> typing.Any:
    if response.done:
        return None
    # A read that doesn't wait ends at the newest Record.
    if not response.records:
        return request if request.wait else None
    return _read_after(request, response.records[-1].offset)


def resume_read_request(request: typing.Any, record: typing.Any) -> typing.Any:
    return _read_after(request, record.offset)


def _read_after(request: typing.Any, offset: bytes) -> typing.Any:
    return dataclasses.replace(request, after_offset=offset)
