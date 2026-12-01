# ClusterFuzzLite's build image for kynex-core's fuzz targets (see build.sh).
# Pinned by digest; Dependabot bumps it.
FROM gcr.io/oss-fuzz-base/base-builder-rust@sha256:354cda6dc7148d929573b70399280ca2ae7768ddd1cf9b6bca4872e5e361ec2d
COPY . $SRC/kynex
WORKDIR $SRC/kynex
COPY .clusterfuzzlite/build.sh $SRC/
