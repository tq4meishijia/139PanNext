#!/usr/bin/env bash
# Local-only Rust MSVC toolchain environment (no Visual Studio install needed on this machine).
# rustup rust-lld linker + xwin CRT/SDK headers & libs + official MS SDK rc.exe + LLVM clang (--driver-mode=cl) + llvm-lib.
export PATH="/c/Users/Administrator/.cargo/bin:/c/tmp/ms-sdk-bin:$PATH"
LLDDIR="C://Users//Administrator//.rustup//toolchains//stable-x86_64-pc-windows-msvc//lib//rustlib//x86_64-pc-windows-msvc//bin"
export RUSTFLAGS="-C linker=${LLDDIR}\\rust-lld.exe"
export LIB="C://xwin-sdk//crt//lib//x86_64;C://xwin-sdk//sdk//lib//ucrt//x86_64;C://xwin-sdk//sdk//lib//um//x86_64"
export INCLUDE="C://xwin-sdk//crt//include;C://xwin-sdk//sdk//include//ucrt;C://xwin-sdk//sdk//include//um;C://xwin-sdk//sdk//include//shared;C://xwin-sdk//sdk//include//winrt"
export RC="C://tmp//ms-sdk-bin//rc.exe"
export CC="C://tmp//llvm-toolchain//bin//clang.exe"
export CXX="C://tmp//llvm-toolchain//bin//clang.exe"
export CFLAGS="--driver-mode=cl"
export CXXFLAGS="--driver-mode=cl /EHsc"
export AR="C://tmp//llvm-toolchain//bin//llvm-lib.exe"
export CARGO_TERM_COLOR=always
