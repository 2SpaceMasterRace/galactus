"""Sphinx configuration; no network is required for the documentation build."""

from galactus import __version__

project = "Galactus"
release = __version__
extensions = [
    "myst_parser",
    "sphinx.ext.autodoc",
    "sphinx.ext.napoleon",
    "sphinx_autodoc_typehints",
    "sphinx.ext.intersphinx",
]
html_theme = "furo"
# Standalone CI diagram sources are linked as downloads from the index.
exclude_patterns = ["_build", "ci/*/diagram.md"]
autodoc_typehints = "description"
autodoc_member_order = "bysource"
nitpicky = False

myst_heading_anchors = 3
