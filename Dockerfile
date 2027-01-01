FROM rust:1.101-trixie@sha256:5acc77a1b13f4770295cabb9bec92ad15fea1f773af2e468a26af954b2fb31be AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    --mount=type=secret,id=build_ca \
    if test -s /run/secrets/build_ca; then export CARGO_HTTP_CAINFO=/run/secrets/build_ca; fi; \
    cargo build --release --locked && cp target/release/dailyschedule /binary

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS runtime
ARG VCS_REF
LABEL org.opencontainers.image.source="https://github.com/rafaelvitoadrian/dailyschedule-ifintrack" \
      org.opencontainers.image.revision=$VCS_REF
COPY --chmod=755 --from=build /binary /usr/local/bin/dailyschedule
USER 65532:65532
ENV SERVER_PORT=9092 RUST_LOG=info,sqlx=warn
EXPOSE 9092
HEALTHCHECK --interval=20s --timeout=7s --start-period=10s --retries=3 CMD ["dailyschedule","health"]
ENTRYPOINT ["/usr/local/bin/dailyschedule"]
CMD ["serve"]
