"""The WPT servers of the WebDriver lane, without Nagle's algorithm.

wptserve writes the status line and every header with a `send` of its own.
With Nagle's algorithm the second packet waits for the ACK of the first, and
Linux delays that ACK by 40 ms on a connection that is reused. Every request
then takes 42 ms, whatever the browser does, and a test with 170 requests in a
row runs past its budget.

wptserve runs each server in a spawned process, which imports its start
function by name. A patch of the parent process does not reach it, so these
functions apply the setting where the server runs.
"""

from __future__ import annotations

from typing import Any


def disable_nagle_algorithm() -> None:
    """https://docs.python.org/3/library/socketserver.html"""
    from wptserve.server import BaseWebTestRequestHandler

    BaseWebTestRequestHandler.disable_nagle_algorithm = True


def start_http_server(*args: Any, **kwargs: Any) -> Any:
    from tools.serve import serve

    disable_nagle_algorithm()
    return serve.start_http_server(*args, **kwargs)


def start_https_server(*args: Any, **kwargs: Any) -> Any:
    from tools.serve import serve

    disable_nagle_algorithm()
    return serve.start_https_server(*args, **kwargs)


def start_http2_server(*args: Any, **kwargs: Any) -> Any:
    from tools.serve import serve

    disable_nagle_algorithm()
    return serve.start_http2_server(*args, **kwargs)
