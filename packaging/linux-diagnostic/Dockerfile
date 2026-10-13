# Ephemeral toolchain image for the Sema Linux container diagnostic.
#
# HONESTY LABEL: containers built from this image produce
# `sema.linux-container-diagnostic/v1` evidence only. They are NOT hosted
# runners and their reports must never be presented as the required
# macos-arm64 / linux-x86_64 / windows-x86_64 hosted-runner matrix evidence.
#
# The driver resolves the ubuntu:22.04 manifest digest at pull time and passes
# it back in as BASE, so the exact base image used is pinned for the run and
# recorded in the report (record-and-pin, never a trusted label).
ARG BASE=ubuntu:22.04
FROM ${BASE}

ARG DEBIAN_FRONTEND=noninteractive

# Build prerequisites for the locked workspace (`cc` + `ring` need a C
# toolchain; `file` is required by scripts/install.sh; xz-utils provides
# liblzma for tar.xz packaging) and pinned CPython 3.12 from deadsnakes.
# The apt list cache is left in place: the image is ephemeral by contract
# (the driver removes it after the run), so no destructive cleanup is needed.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential \
        ca-certificates \
        curl \
        file \
        gnupg \
        pkg-config \
        software-properties-common \
        xz-utils \
    && add-apt-repository -y ppa:deadsnakes/ppa \
    && apt-get update \
    && apt-get install -y --no-install-recommends python3.12

# Pinned Rust toolchain 1.98.0 via a checksum-verified rustup-init 1.29.0
# (no pipe-to-shell: the installer binary is downloaded, digest-asserted
# against the constants below, and only then executed). The in-container gate
# runner re-asserts `rustc 1.98.0` and the host triple at run time; the image
# never self-certifies.
ARG RUSTUP_VERSION=1.29.0
ARG RUSTUP_SHA256_AARCH64=9732d6c5e2a098d3521fca8145d826ae0aaa067ef2385ead08e6feac88fa5792
ARG RUSTUP_SHA256_X86_64=4acc9acc76d5079515b46346a485974457b5a79893cfb01112423c89aeb5aa10
RUN set -eu; \
    machine="$(uname -m)"; \
    case "${machine}" in \
      aarch64) triple=aarch64-unknown-linux-gnu; expected="${RUSTUP_SHA256_AARCH64}" ;; \
      x86_64) triple=x86_64-unknown-linux-gnu; expected="${RUSTUP_SHA256_X86_64}" ;; \
      *) echo "unsupported diagnostic machine: ${machine}" >&2; exit 1 ;; \
    esac; \
    curl --proto '=https' --tlsv1.2 -sSf -o /usr/local/bin/rustup-init \
      "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/${triple}/rustup-init"; \
    echo "${expected}  /usr/local/bin/rustup-init" | sha256sum -c -; \
    chmod 0755 /usr/local/bin/rustup-init; \
    /usr/local/bin/rustup-init -y --profile minimal \
      --default-toolchain 1.98.0 --no-modify-path; \
    rm /usr/local/bin/rustup-init

ENV PATH=/root/.cargo/bin:${PATH} \
    CARGO_TERM_COLOR=never \
    RUSTUP_TERM_COLOR=never

# Fail closed at image build if the pins did not materialize.
RUN test "$(rustc --version | cut -d' ' -f2)" = "1.98.0" \
    && cargo --version \
    && rustup --version \
    && python3.12 --version
