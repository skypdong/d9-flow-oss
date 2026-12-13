# Compile the model-free three-stage producer from the closed, Dockerfile-specific allowlisted source context.
FROM rust:1.100.0-bookworm@sha256:ade39a710ef85f3506cffcfec3e8a24ba090badef1dff2fb798f71d878833fea AS build
WORKDIR /build
COPY rust-toolchain.toml ./
COPY backend/Cargo.toml backend/Cargo.lock ./backend/
COPY backend/src ./backend/src
COPY backend/resources ./backend/resources
COPY runner/schemas ./runner/schemas
COPY runner/prompts ./runner/prompts
RUN cargo build --release --locked --manifest-path backend/Cargo.toml --bin d9-flow-analysis-worker

# The trusted finite analysis fixture worker has no shell entrypoint, Docker client or provider configuration.
FROM debian@sha256:f9c6a2fd2ddbc23e336b6257a5245e31f996953ef06cd13a59fa0a1df2d5c252
COPY --from=build --chmod=0555 /build/backend/target/release/d9-flow-analysis-worker /worker/d9-flow-analysis-worker
ENV PATH=/usr/bin:/bin HOME=/nonexistent LANG=C LC_ALL=C
WORKDIR /worker
USER 65532:65532
# This bounds the approved finite producer; whole-controller death is not an unattended-safety claim.
ENTRYPOINT ["/usr/bin/timeout", "--signal=TERM", "--kill-after=2s", "28s", "/worker/d9-flow-analysis-worker"]
