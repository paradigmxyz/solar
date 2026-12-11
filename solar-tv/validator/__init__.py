"""Load the validator from the same source bytes its audit records identify."""

import sys
from importlib.abc import MetaPathFinder
from importlib.machinery import SourceFileLoader
from importlib.util import spec_from_file_location
from pathlib import Path
from types import MappingProxyType

_directory = Path(__file__).resolve().parent
SOURCES = MappingProxyType(
    {
        path: path.read_bytes()
        for path in _directory.glob("*.py")
        if path.name != "__init__.py"
    }
)


class _SnapshotLoader(SourceFileLoader):
    def get_code(self, fullname):
        return self.source_to_code(SOURCES[Path(self.path)], self.path)


class _SourceSnapshot(MetaPathFinder):
    def find_spec(self, fullname, path=None, target=None):
        package, _, name = fullname.rpartition(".")
        if package == __name__:
            source = _directory / f"{name}.py"
            if source in SOURCES:
                return spec_from_file_location(
                    fullname, source, loader=_SnapshotLoader(fullname, str(source))
                )
            raise ModuleNotFoundError(
                f"{fullname} is absent from the validator snapshot"
            )
        return None


sys.meta_path.insert(0, _SourceSnapshot())
