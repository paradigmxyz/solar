"""Canceled swap-pair certificates."""

from .common import Unsupported


def propose(model, catalog):
    return []


def certificate(name, swap, catalog, *, chunked=False):
    raise Unsupported("swap-pair certificates are not implemented in this checker")
