# ClusterFuzzLite's build image for kynex-core's fuzz targets (see build.sh).
# Pinned by digest; Dependabot bumps it.
FROM gcr.io/oss-fuzz-base/base-builder-rust@sha256:f60111916a200cfa7ec392ffbb2ae38aabbfa56128882ca3963188e1fae98da3
COPY . $SRC/kynex
WORKDIR $SRC/kynex
COPY .clusterfuzzlite/build.sh $SRC/
