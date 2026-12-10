# Supply a reviewed Python image digest and exact toolkit version at build time.
ARG BASE_IMAGE
FROM ${BASE_IMAGE}
ARG TOOLKIT_SPEC
RUN python -m pip install --no-cache-dir "${TOOLKIT_SPEC}"
COPY benchmarks/worker.py /app/worker.py
ENV OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 MKL_NUM_THREADS=1
WORKDIR /app
ENTRYPOINT ["python", "/app/worker.py"]
