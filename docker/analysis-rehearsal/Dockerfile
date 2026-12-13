# Builds the existing approval integration tests into a fixed, model-free worker.
FROM rust:1.100.0-bookworm@sha256:ade39a710ef85f3506cffcfec3e8a24ba090badef1dff2fb798f71d878833fea AS build
WORKDIR /build
COPY rust-toolchain.toml ./
COPY backend/Cargo.toml backend/Cargo.lock ./backend/
COPY backend/src ./backend/src
COPY backend/resources ./backend/resources
COPY runner ./runner
COPY backend/tests/approvals.rs ./backend/tests/
RUN cargo test --release --locked --manifest-path backend/Cargo.toml --test approvals --no-run \
    && set -- $(find backend/target/release -type f -executable -name 'approvals-*') \
    && test "$#" -eq 1 \
    && install -m 0555 "$1" /d9-flow-analysis-rehearsal

FROM debian@sha256:f9c6a2fd2ddbc23e336b6257a5245e31f996953ef06cd13a59fa0a1df2d5c252
COPY --from=build --chmod=0555 /d9-flow-analysis-rehearsal /worker/d9-flow-analysis-rehearsal
ENV PATH=/usr/bin:/bin HOME=/nonexistent LANG=C LC_ALL=C
LABEL d9.analysis-rehearsal.protocol="1"
WORKDIR /worker
USER 65532:65532
ENTRYPOINT ["/usr/bin/timeout", "--signal=TERM", "--kill-after=2s", "28s", "/worker/d9-flow-analysis-rehearsal", "--exact", "one_worker_fake_provider_rehearses_both_gates", "--nocapture", "--test-threads=1"]
