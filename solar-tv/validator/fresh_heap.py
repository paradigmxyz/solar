"""Fresh-heap symbolic checks."""

from .common import Unsupported


def extent(*args, **kwargs):
    raise Unsupported("fresh-heap extent proofs are not implemented in this checker")


def check(*args, **kwargs):
    raise Unsupported("fresh-heap checks are not implemented in this checker")
