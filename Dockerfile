# hadrs: one static musl binary on scratch, running as non-root.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev ca-certificates
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY benches ./benches
COPY examples ./examples
RUN cargo build --release --locked --bin hadrs && cp target/release/hadrs /hadrs

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /hadrs /hadrs
USER 65534:65534
ENV HADRS_CONFIG=/config/hadrs.toml
# Reached only by the proxy over a shared Docker network; publish no port.
EXPOSE 8123
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["/hadrs", "healthcheck"]
ENTRYPOINT ["/hadrs"]
