"""The support helper of the event-log sample's method that doesn't wait."""

_unsent_appends: list[tuple[object, object]] = []


def append_events_no_wait(nexus_client: object, request: object) -> None:
    """Keep an append for a later send, in call order, as an SDK queue does."""
    _unsent_appends.append((nexus_client, request))


def take_unsent_appends() -> list[tuple[object, object]]:
    """Return the kept appends in call order, and forget them."""
    appends = list(_unsent_appends)
    _unsent_appends.clear()
    return appends
