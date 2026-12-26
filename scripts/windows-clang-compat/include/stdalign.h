/*
 * Local Windows build compatibility for the bundled clang used by
 * scripts/rust-env-xwin.sh. That slim toolchain ships clang.exe without its
 * resource-directory C headers, while ring (tauri-plugin-updater dependency)
 * includes <stdalign.h>. Standard C11 spelling is already supported by clang,
 * so only the standard macro aliases are needed here.
 *
 * Not used on MSVC/Normal CI: only pass
 *   -Iscripts/windows-clang-compat/include
 * with CFLAGS/CXXFLAGS when building with that slim clang toolchain.
 */
#ifndef PAN_CLANG_COMPAT_STDALIGN_H
#define PAN_CLANG_COMPAT_STDALIGN_H

#ifndef __cplusplus
#define alignas _Alignas
#define alignof _Alignof
#endif

#define __alignas_is_defined 1
#define __alignof_is_defined 1

#endif
