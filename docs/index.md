# Galactus Python

Alpha: APIs will change before 1.0.

The goal is deterministic preparation of text for pretraining, with inspectable
decisions and token lineage. Model training, the Rust core and the web UI are
outside this component. Reference algorithms prioritize correctness; production
performance and external integrations remain explicitly qualified.

```{toctree}
:maxdepth: 2

design
configuration
integration
api
rfcs/0001-contracts
rfcs/0002-analytics-integration
implementation-report
ci/ci
ci/python/python
ci/rust/rust
ci/typescript/typescript
```

An executable, empty-input example:

```python
from galactus._reference.bpe import ByteBPE

assert ByteBPE().decode(ByteBPE().encode("")) == ""
```

CI diagram sources: {download}`Python <ci/python/diagram.md>`,
{download}`Rust <ci/rust/diagram.md>`, {download}`TypeScript <ci/typescript/diagram.md>`.
