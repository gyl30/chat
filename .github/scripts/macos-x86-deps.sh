#!/usr/bin/env bash
set -euxo pipefail

deps="$1"
llvm="$(brew --prefix llvm)"
llvm_version="$(brew list --versions llvm | awk '{print $2}')"
llvm_version="${llvm_version%%_*}"
cores="$(sysctl -n hw.ncpu)"
work="$(mktemp -d)"
qt_version="6.12.1"
target="13.0"
mkdir -p "$deps"

if [ ! -e "$deps/lib/libc++.1.dylib" ]; then
  git clone --quiet --depth 1 --branch "llvmorg-$llvm_version" https://github.com/llvm/llvm-project "$work/llvm-project"
  cmake -S "$work/llvm-project/runtimes" -B "$work/runtimes" -G Ninja -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER="$llvm/bin/clang" -DCMAKE_CXX_COMPILER="$llvm/bin/clang++" \
    -DCMAKE_OSX_ARCHITECTURES=x86_64 -DCMAKE_OSX_DEPLOYMENT_TARGET="$target" -DCMAKE_INSTALL_PREFIX="$deps" \
    -DLLVM_ENABLE_RUNTIMES="libunwind;libcxxabi;libcxx" -DLLVM_INCLUDE_TESTS=OFF \
    -DLIBCXX_INCLUDE_TESTS=OFF -DLIBCXX_INCLUDE_BENCHMARKS=OFF -DLIBCXXABI_INCLUDE_TESTS=OFF -DLIBUNWIND_INCLUDE_TESTS=OFF
  cmake --build "$work/runtimes"
  cmake --install "$work/runtimes"
fi

cxx_flags="-arch x86_64 -mmacosx-version-min=$target -stdlib=libc++ -nostdinc++ -isystem $deps/include/c++/v1"
link_flags="-arch x86_64 -L$deps/lib -Wl,-rpath,$deps/lib"

if [ ! -e "$deps/lib/libssl.3.dylib" ]; then
  curl -fsSL https://github.com/openssl/openssl/releases/download/openssl-3.5.10/openssl-3.5.10.tar.gz | tar -xz -C "$work"
  (cd "$work/openssl-3.5.10" && ./Configure darwin64-x86_64-cc --prefix="$deps" --openssldir="$deps/ssl" shared no-tests "-mmacosx-version-min=$target" \
    && make -j"$cores" && make install_sw)
fi

if [ ! -d "$deps/lib/cmake/Boost-1.92.0" ]; then
  curl -fsSL https://github.com/boostorg/boost/releases/download/boost-1.92.0/boost-1.92.0-cmake.tar.xz | tar -xJ -C "$work"
  cmake -S "$work/boost-1.92.0" -B "$work/boost" -G Ninja -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_COMPILER="$llvm/bin/clang" -DCMAKE_CXX_COMPILER="$llvm/bin/clang++" \
    -DCMAKE_OSX_ARCHITECTURES=x86_64 -DCMAKE_OSX_DEPLOYMENT_TARGET="$target" -DCMAKE_INSTALL_PREFIX="$deps" \
    -DCMAKE_CXX_FLAGS="$cxx_flags" -DCMAKE_SHARED_LINKER_FLAGS="$link_flags" -DCMAKE_EXE_LINKER_FLAGS="$link_flags" \
    -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DBUILD_TESTING=OFF \
    -DBOOST_INCLUDE_LIBRARIES="url;system;pfr;locale;assert;config;core;mp11;throw_exception;type_traits;winapi" \
    -DBOOST_LOCALE_ENABLE_ICU=OFF
  cmake --build "$work/boost"
  cmake --install "$work/boost"
fi

qt_ready() {
  local qt="$deps/qt/$qt_version/macos" module
  for module in Qt6 Qt6Widgets Qt6Svg Qt6Multimedia; do
    test -s "$qt/lib/cmake/$module/${module}Config.cmake" || return 1
  done
  test -x "$qt/bin/macdeployqt"
}

if ! qt_ready; then
  python3 -m venv "$work/venv"
  "$work/venv/bin/pip" install --quiet aqtinstall
  "$work/venv/bin/aqt" install-qt mac desktop "$qt_version" clang_64 -m qtmultimedia -O "$deps/qt"
  qt_ready
fi
