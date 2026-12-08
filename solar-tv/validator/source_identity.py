"""Independent source-node rendering shared by CFG certificates.

The full renderer is not part of this snapshot; keep the boundary explicit so
callers get an unsupported result instead of an import failure.
"""

from .common import Unsupported

INTERACTION_OPS: set[str] = set()


def render_nodes(*args, **kwargs):
    raise Unsupported("source-node rendering is not implemented in this checker")
