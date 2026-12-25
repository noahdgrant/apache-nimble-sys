#!/usr/bin/env bash
# Copies the C code that the controller needs into vendor/.
#
# It is not in submodules because Cargo clones those in full for everyone whose
# dependencies name this repository, even when they do not build it, and CMSIS_5 alone
# is more than 250 MB.
#
# To update, change the versions, run this, and compare the settings in
# apache-nimble-sys/include/syscfg/syscfg.h with NimBLE's syscfg.yml files.
set -euo pipefail

nimble=nimble_1_11_0_tag
nrfx=v3.4.0
cmsis=5.9.0

cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fetch() { # name, URL, tag, paths
    local name=$1 url=$2 tag=$3
    shift 3
    git clone --quiet --depth 1 --branch "$tag" -c advice.detachedHead=false "$url" "$work/$name"
    rm -rf "vendor/$name"
    mkdir -p "vendor/$name"
    (cd "$work/$name" && cp --parents -r "$@" "$OLDPWD/vendor/$name")
    git -C "$work/$name" rev-parse HEAD >"vendor/$name/COMMIT"
}

fetch mynewt-nimble https://github.com/apache/mynewt-nimble "$nimble" \
    LICENSE NOTICE \
    nimble/controller/{include,src,syscfg.yml} \
    nimble/drivers/nrf5x/{include,src,syscfg.yml} \
    nimble/{include,syscfg.yml} \
    nimble/transport/{include,src,syscfg.yml} \
    porting/nimble/{include,src}
fetch nrfx https://github.com/NordicSemiconductor/nrfx "$nrfx" \
    LICENSE nrfx.h drivers/nrfx_{common,errors,ext,utils,utils_internal}.h hal haly soc mdk
fetch CMSIS_5 https://github.com/ARM-software/CMSIS_5 "$cmsis" \
    LICENSE.txt \
    CMSIS/Core/Include/{cmsis_compiler,cmsis_gcc,cmsis_version,core_cm4,mpu_armv7}.h

# Only the chips that apache-nimble supports.
find vendor/nrfx/mdk -type f ! -name '*.h' -delete
find vendor/nrfx/{mdk,soc} -type f -name '*nrf[0-9]*' ! -name '*nrf52832*' \
    ! -name '*nrf52833*' ! -name '*nrf52840*' ! -name nrf52.h ! -name nrf52_bitfields.h \
    ! -name nrf51_to_nrf52.h ! -name nrf52_name_change.h ! -name system_nrf52.h \
    ! -name '*_erratas.h' -delete
find vendor -type d -empty -delete
