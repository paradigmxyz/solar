"""MIR phase-advance certificates."""

from .common import Unsupported


def check(*args, **kwargs):
    raise Unsupported("phase-advance certificates are not implemented in this checker")
