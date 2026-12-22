# ClusterFuzzLite's build image for kynex-core's fuzz targets (see build.sh).
# Pinned by digest; Dependabot bumps it.
FROM gcr.io/oss-fuzz-base/base-builder-rust@sha256:541705229a909aa61d989856bd20f69229b593ab1d8cf298dddb02e1f7a8ba13
COPY . $SRC/kynex
WORKDIR $SRC/kynex
COPY .clusterfuzzlite/build.sh $SRC/
