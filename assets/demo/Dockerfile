# VHS records in Linux, so agses is built for Linux first
FROM rust:1.100.1-slim-trixie AS agses
WORKDIR /agses
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release --locked

FROM ghcr.io/charmbracelet/vhs:v0.11.0
COPY --from=agses /agses/target/release/agses /usr/local/bin/agses
