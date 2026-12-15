FROM rust:1-slim AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --bin planpeek

FROM debian:bookworm-slim
COPY --from=builder /src/target/release/planpeek /usr/local/bin/planpeek
USER nobody
ENTRYPOINT ["planpeek", "mcp"]
