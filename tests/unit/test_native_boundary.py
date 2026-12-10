import sys
from types import ModuleType

import pytest
from galactus.client import ServiceClient
from galactus.errors import IntegrationUnavailable


def test_partial_native_extension_is_actionable(monkeypatch, tmp_path):
    module = ModuleType("galactus._core")
    monkeypatch.setitem(sys.modules, "galactus._core", module)
    import galactus

    monkeypatch.setattr(galactus, "_core", module, raising=False)
    with pytest.raises(IntegrationUnavailable, match="bindings missing exact"):
        ServiceClient(tmp_path / "native", backend="rust")
    assert not (tmp_path / "native").exists()


def test_wrong_native_abi_is_rejected(monkeypatch, tmp_path):
    module = ModuleType("galactus._core")
    for name in ("exact", "deduplicate", "train", "encode", "pack"):
        setattr(module, name, lambda *_: None)
    module.__dict__["ABI_VERSION"] = "wrong"
    monkeypatch.setitem(sys.modules, "galactus._core", module)
    import galactus

    monkeypatch.setattr(galactus, "_core", module, raising=False)
    with pytest.raises(IntegrationUnavailable, match="ABI"):
        ServiceClient(tmp_path / "native", backend="rust")
