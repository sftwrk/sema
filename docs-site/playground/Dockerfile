# The pinned Cranelift 0.136.2 requires Rust >= 1.96.
# Match the release toolchain exercised by the native gates.
FROM rust:1.98.0-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY vendor ./vendor
COPY stdlib ./stdlib
RUN cargo build --locked --release -p sema-cli

FROM python:3.13-slim
# Python runs only from a venv; the stdlib-only server installs nothing into it.
RUN python3 -m venv /opt/venv
ENV VIRTUAL_ENV=/opt/venv PATH=/opt/venv/bin:$PATH
RUN useradd --create-home --uid 10001 runner
COPY --from=build /src/target/release/sema /usr/local/bin/sema
COPY docs-site/playground/server.py /app/server.py
COPY docs-site/playground/policy.json /etc/sema/playground-policy.json
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
USER 10001:10001
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=2s --retries=3 CMD ["python", "-c", "from urllib.request import urlopen; urlopen('http://127.0.0.1:8080/healthz', timeout=1).read()"]
CMD ["python", "/app/server.py"]
