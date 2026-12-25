#ifndef _STDBIT_H_
#define _STDBIT_H_

#include <limits.h>
#include <stdbool.h>

#define __STDC_VERSION_STDBIT_H__ 202311L
#define __STDC_ENDIAN_LITTLE__ __ORDER_LITTLE_ENDIAN__
#define __STDC_ENDIAN_BIG__ __ORDER_BIG_ENDIAN__
#define __STDC_ENDIAN_NATIVE__ __BYTE_ORDER__

#define __HX_BITS(type) ((unsigned int)sizeof(type) * CHAR_BIT)
#define __HX_BIT_FUNCTIONS(suffix, type) \
	static inline unsigned int stdc_leading_zeros_##suffix(type x) \
	{ \
		return x == 0 ? __HX_BITS(type) : (unsigned int)__builtin_clzll(x) - (64 - __HX_BITS(type)); \
	} \
	static inline unsigned int stdc_leading_ones_##suffix(type x) \
	{ \
		return stdc_leading_zeros_##suffix((type)~x); \
	} \
	static inline unsigned int stdc_trailing_zeros_##suffix(type x) \
	{ \
		return x == 0 ? __HX_BITS(type) : (unsigned int)__builtin_ctzll(x); \
	} \
	static inline unsigned int stdc_trailing_ones_##suffix(type x) \
	{ \
		return stdc_trailing_zeros_##suffix((type)~x); \
	} \
	static inline unsigned int stdc_first_leading_one_##suffix(type x) \
	{ \
		return x == 0 ? 0 : stdc_leading_zeros_##suffix(x) + 1; \
	} \
	static inline unsigned int stdc_first_leading_zero_##suffix(type x) \
	{ \
		return stdc_first_leading_one_##suffix((type)~x); \
	} \
	static inline unsigned int stdc_first_trailing_one_##suffix(type x) \
	{ \
		return x == 0 ? 0 : stdc_trailing_zeros_##suffix(x) + 1; \
	} \
	static inline unsigned int stdc_first_trailing_zero_##suffix(type x) \
	{ \
		return stdc_first_trailing_one_##suffix((type)~x); \
	} \
	static inline unsigned int stdc_count_ones_##suffix(type x) \
	{ \
		return (unsigned int)__builtin_popcountll(x); \
	} \
	static inline unsigned int stdc_count_zeros_##suffix(type x) \
	{ \
		return stdc_count_ones_##suffix((type)~x); \
	} \
	static inline bool stdc_has_single_bit_##suffix(type x) \
	{ \
		return x != 0 && (x & (type)(x - 1)) == 0; \
	} \
	static inline unsigned int stdc_bit_width_##suffix(type x) \
	{ \
		return __HX_BITS(type) - stdc_leading_zeros_##suffix(x); \
	} \
	static inline type stdc_bit_floor_##suffix(type x) \
	{ \
		return x == 0 ? 0 : (type)(1ULL << (stdc_bit_width_##suffix(x) - 1)); \
	} \
	static inline type stdc_bit_ceil_##suffix(type x) \
	{ \
		unsigned int width = x <= 1 ? 0 : stdc_bit_width_##suffix((type)(x - 1)); \
		return width == __HX_BITS(type) ? 0 : (type)(1ULL << width); \
	}

__HX_BIT_FUNCTIONS(uc, unsigned char)
__HX_BIT_FUNCTIONS(us, unsigned short)
__HX_BIT_FUNCTIONS(ui, unsigned int)
__HX_BIT_FUNCTIONS(ul, unsigned long)
__HX_BIT_FUNCTIONS(ull, unsigned long long)

#ifdef __cplusplus
#define __HX_BIT_OVERLOADS(result, name) \
	extern "C++" { \
	static inline result(unsigned char) stdc_##name(unsigned char x) { return stdc_##name##_uc(x); } \
	static inline result(unsigned short) stdc_##name(unsigned short x) { return stdc_##name##_us(x); } \
	static inline result(unsigned int) stdc_##name(unsigned int x) { return stdc_##name##_ui(x); } \
	static inline result(unsigned long) stdc_##name(unsigned long x) { return stdc_##name##_ul(x); } \
	static inline result(unsigned long long) stdc_##name(unsigned long long x) { return stdc_##name##_ull(x); } \
	}
#define __HX_COUNT(type) unsigned int
#define __HX_TRUTH(type) bool
#define __HX_SAME(type) type
__HX_BIT_OVERLOADS(__HX_COUNT, leading_zeros)
__HX_BIT_OVERLOADS(__HX_COUNT, leading_ones)
__HX_BIT_OVERLOADS(__HX_COUNT, trailing_zeros)
__HX_BIT_OVERLOADS(__HX_COUNT, trailing_ones)
__HX_BIT_OVERLOADS(__HX_COUNT, first_leading_zero)
__HX_BIT_OVERLOADS(__HX_COUNT, first_leading_one)
__HX_BIT_OVERLOADS(__HX_COUNT, first_trailing_zero)
__HX_BIT_OVERLOADS(__HX_COUNT, first_trailing_one)
__HX_BIT_OVERLOADS(__HX_COUNT, count_zeros)
__HX_BIT_OVERLOADS(__HX_COUNT, count_ones)
__HX_BIT_OVERLOADS(__HX_TRUTH, has_single_bit)
__HX_BIT_OVERLOADS(__HX_COUNT, bit_width)
__HX_BIT_OVERLOADS(__HX_SAME, bit_floor)
__HX_BIT_OVERLOADS(__HX_SAME, bit_ceil)
#else
#define __HX_BIT_CHOOSE(name, x) \
	_Generic((x), unsigned char: name##_uc, unsigned short: name##_us, unsigned int: name##_ui, \
		 unsigned long: name##_ul, unsigned long long: name##_ull)(x)
#define stdc_leading_zeros(x) __HX_BIT_CHOOSE(stdc_leading_zeros, x)
#define stdc_leading_ones(x) __HX_BIT_CHOOSE(stdc_leading_ones, x)
#define stdc_trailing_zeros(x) __HX_BIT_CHOOSE(stdc_trailing_zeros, x)
#define stdc_trailing_ones(x) __HX_BIT_CHOOSE(stdc_trailing_ones, x)
#define stdc_first_leading_zero(x) __HX_BIT_CHOOSE(stdc_first_leading_zero, x)
#define stdc_first_leading_one(x) __HX_BIT_CHOOSE(stdc_first_leading_one, x)
#define stdc_first_trailing_zero(x) __HX_BIT_CHOOSE(stdc_first_trailing_zero, x)
#define stdc_first_trailing_one(x) __HX_BIT_CHOOSE(stdc_first_trailing_one, x)
#define stdc_count_zeros(x) __HX_BIT_CHOOSE(stdc_count_zeros, x)
#define stdc_count_ones(x) __HX_BIT_CHOOSE(stdc_count_ones, x)
#define stdc_has_single_bit(x) __HX_BIT_CHOOSE(stdc_has_single_bit, x)
#define stdc_bit_width(x) __HX_BIT_CHOOSE(stdc_bit_width, x)
#define stdc_bit_floor(x) __HX_BIT_CHOOSE(stdc_bit_floor, x)
#define stdc_bit_ceil(x) __HX_BIT_CHOOSE(stdc_bit_ceil, x)
#endif

#endif
