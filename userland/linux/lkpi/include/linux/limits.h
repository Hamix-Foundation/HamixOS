/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_LIMITS_H
#define HXLKPI_LIMITS_H

#define U8_MAX ((u8)~0u)
#define U16_MAX ((u16)~0u)
#define U32_MAX ((u32)~0u)
#define U64_MAX (~0ull)
#define S32_MAX ((s32)(U32_MAX >> 1))
#define INT_MAX S32_MAX
#define UINT_MAX (~0u)
#define ULONG_MAX (~0ul)

#endif
