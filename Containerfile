# Printer Control Center on Linux.
#   podman build --format docker -t th3-pcc .    # docker format keeps HEALTHCHECK
#   podman run -d --name th3-pcc --network host --device /dev/bus/usb/001/005 \
#     -v th3-pcc:/data --read-only --tmpfs /tmp --cap-drop=ALL \
#     --security-opt=no-new-privileges th3-pcc
# README "Run in a container" explains each flag.

FROM docker.io/library/rust:1.98-slim-trixie@sha256:4cd829461bd5c4d511c32e269da9cb8929223b666519d8004e35fc8d1d771ab7 AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY index.html ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
 && install -D target/release/th3-pcc /out/th3-pcc

FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
# cups + cups-filters: cupsfilter and the raster filters brother-print drives.
# imagemagick + libheif plugins (read and write HEIC), poppler-utils, qpdf: what sips and Automator do on a Mac.
# tesseract with Thai and English: scan to text. fonts-thai-tlwg + the pdf.utf-8.th charset:
# Thai in printed .txt files (texttopdf doesn't shape Thai, so tone marks get their own column).
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      cups cups-filters \
      imagemagick libheif-plugin-libde265 libheif-plugin-x265 poppler-utils qpdf \
      tesseract-ocr tesseract-ocr-eng tesseract-ocr-tha \
      fonts-thai-tlwg \
 && rm -rf /var/lib/apt/lists/* \
 && cs=/usr/share/cups/charsets \
 && cp "$cs/pdf.utf-8.simple" "$cs/pdf.utf-8.th" \
 && echo "0E00 0E7F ltor single TlwgMono TlwgMono:bold TlwgMono:oblique TlwgMono:bold:oblique" >> "$cs/pdf.utf-8.th" \
 && ln -sf pdf.utf-8.th "$cs/pdf.utf-8" \
 && useradd --uid 10001 --user-group --home-dir /data --create-home pcc
COPY --from=build /out/th3-pcc /usr/local/bin/th3-pcc
ENV HOME=/data XDG_CONFIG_HOME=/data/config
VOLUME ["/data"]
USER 10001:10001
WORKDIR /data
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD ["th3-pcc", "health"]
LABEL org.opencontainers.image.title="th3-pcc" \
      org.opencontainers.image.description="Printer Control Center: run a Brother printer from a phone or the terminal" \
      org.opencontainers.image.source="https://github.com/th3r-dev/printer-control-center" \
      org.opencontainers.image.licenses="GPL-2.0-or-later"
ENTRYPOINT ["th3-pcc"]
CMD ["serve"]
