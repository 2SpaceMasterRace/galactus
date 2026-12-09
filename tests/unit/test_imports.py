import sys
from importlib import import_module


def test_public_package_import_does_not_load_the_rust_extension():
    import_module("galactus")

    assert "galactus._core" not in sys.modules
