FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/glance /usr/local/bin/glance
WORKDIR /data
EXPOSE 8080
# Mount a directory containing config.yaml (and tasks.md) at /data.
CMD ["glance", "--config", "/data/config.yaml", "serve"]
