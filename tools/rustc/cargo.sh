#!/bin/sh
# Runs Cargo with Oak's rustc (main.rs and rdr.rs beside this), which rebuilds
# less after an edit:
#
#   tools/rustc/cargo.sh build --release
#
# The first run for a compiler builds it, in seconds, into target/oak-rustc.
# That needs the compiler's own library:
#
#   rustup component add rustc-dev
#
# Without it, or if this can't be built (a newer compiler changed what it
# uses), Cargo runs as it always does. Cargo keeps what the two built apart.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
cd "$root"
sysroot=$(rustc --print sysroot)
case $(uname -s) in
    MINGW* | MSYS* | CYGWIN*) exe=.exe sysroot=$(cygpath -u "$sysroot") ;;
    *) exe= ;;
esac

# The compiler `rdr.rs` was compared with. Only with it are crates skipped: what
# another writes into a library may be more than the hash there has. Compare
# them, then change this.
compared="rustc 1.97.1 "

# Named by what it is made of: a cache one version of it wrote is never
# read by another.
name=oak-rustc-$({ rustc -vV; cat "$here"/*.rs | tr -d '\r'; } | git hash-object --stdin | cut -c1-12)
dir=${CARGO_TARGET_DIR:-$root/target}/oak-rustc
if [ ! -e "$dir/$name$exe" ]; then
    mkdir -p "$dir"
    if ! ls "$sysroot"/lib/rustlib/*/lib/librustc_driver_impl-*.rmeta >/dev/null 2>&1; then
        echo "Plain rustc: builds are faster after \`rustup component add rustc-dev\` (tools/rustc)." >&2
        exec cargo "$@"
    fi
    case $(rustc -V) in
        "$compared"*) skip="--cfg skip" ;;
        *)
            skip=
            echo "tools/rustc wasn't compared with this compiler: no crate is skipped (see \`compared\` in cargo.sh)." >&2
            ;;
    esac
    # Built under another name first, for a build started meanwhile.
    if ! RUSTC_BOOTSTRAP=1 rustc --edition 2024 -O -C prefer-dynamic -C debuginfo=0 --check-cfg "cfg(skip)" $skip "$here/main.rs" -o "$dir/$name.$$$exe"; then
        echo "Plain rustc: tools/rustc doesn't build with this compiler." >&2
        exec cargo "$@"
    fi
    rm -f "$dir/$name.$$.pdb"
    mv "$dir/$name.$$$exe" "$dir/$name$exe"
fi

# (It needs the compiler's library at hand.)
case $exe in
    .exe) PATH="$sysroot/bin:$PATH" RUSTC_WORKSPACE_WRAPPER=$(cygpath -w "$dir/$name$exe") ;;
    *) LD_LIBRARY_PATH="$sysroot/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" DYLD_LIBRARY_PATH="$sysroot/lib" RUSTC_WORKSPACE_WRAPPER="$dir/$name" ;;
esac
export PATH RUSTC_WORKSPACE_WRAPPER
[ -n "$exe" ] || export LD_LIBRARY_PATH DYLD_LIBRARY_PATH
exec cargo "$@"
