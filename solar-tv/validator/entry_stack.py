"""Caller-entry stack certificates."""

from .common import Unsupported


class Caller:
    def __init__(self, *args, **kwargs):
        raise Unsupported(
            "entry-stack certificates are not implemented in this checker"
        )


def certificate(*args, **kwargs):
    raise Unsupported("entry-stack certificates are not implemented in this checker")


def mask_proof(*args, **kwargs):
    raise Unsupported("entry-stack masks are not implemented in this checker")


def compile_callers(*args, **kwargs):
    raise Unsupported("caller compilation is not implemented in this checker")


def evidence(*args, **kwargs):
    raise Unsupported("caller evidence is not implemented in this checker")
