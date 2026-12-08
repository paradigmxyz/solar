"""Immutable lowering certificates."""

from .common import Unsupported


def bind(*args, **kwargs):
    raise Unsupported(
        "immutable binding certificates are not implemented in this checker"
    )


def project(*args, **kwargs):
    raise Unsupported("immutable projection is not implemented in this checker")
