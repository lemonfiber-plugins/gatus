# The adapter's image: built from this repository, distroless, non-root, with no
# shell and no package manager. Its health check is the binary asking itself.

FROM rust:1.100.1-alpine3.22@sha256:419cec9d3164c20ff947f01dc63ac3f0c826d8dadb04946099353b05526ebfb5 AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs plugin.toml ./
COPY src ./src
RUN cargo build --release --locked --bin gatus-adapter \
    && cp target/release/gatus-adapter /gatus-adapter

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
COPY --from=build /gatus-adapter /gatus-adapter
USER nonroot:nonroot
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 CMD ["/gatus-adapter", "health"]
ENTRYPOINT ["/gatus-adapter"]
