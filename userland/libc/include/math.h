#ifndef _MATH_H_
#define _MATH_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

typedef float float_t;
typedef double double_t;

#undef FLT_EVAL_METHOD
#define FLT_EVAL_METHOD __FLT_EVAL_METHOD__

#define HUGE_VAL __builtin_huge_val()
#define HUGE_VALF __builtin_huge_valf()
#define HUGE_VALL __builtin_huge_vall()
#undef INFINITY
#undef NAN
#define INFINITY __builtin_inff()
#define NAN __builtin_nanf("")

#define FP_INFINITE 0x01
#define FP_NAN 0x02
#define FP_NORMAL 0x04
#define FP_SUBNORMAL 0x08
#define FP_ZERO 0x10

#define FP_ILOGB0 (-__INT_MAX__)
#define FP_ILOGBNAN __INT_MAX__

#define MATH_ERRNO 1
#define MATH_ERREXCEPT 2
#define math_errhandling MATH_ERREXCEPT

#define fpclassify(x) __builtin_fpclassify(FP_NAN, FP_INFINITE, FP_NORMAL, FP_SUBNORMAL, FP_ZERO, x)
#define isfinite(x) __builtin_isfinite(x)
#define isinf(x) __builtin_isinf(x)
#define isnan(x) __builtin_isnan(x)
#define isnormal(x) __builtin_isnormal(x)
#define signbit(x) __builtin_signbit(x)
#define isgreater(x, y) __builtin_isgreater(x, y)
#define isgreaterequal(x, y) __builtin_isgreaterequal(x, y)
#define isless(x, y) __builtin_isless(x, y)
#define islessequal(x, y) __builtin_islessequal(x, y)
#define islessgreater(x, y) __builtin_islessgreater(x, y)
#define isunordered(x, y) __builtin_isunordered(x, y)

#define M_E 2.7182818284590452354
#define M_LOG2E 1.4426950408889634074
#define M_LOG10E 0.43429448190325182765
#define M_LN2 0.69314718055994530942
#define M_LN10 2.30258509299404568402
#define M_PI 3.14159265358979323846
#define MAXFLOAT 3.40282346638528859812e+38F
#define M_PI_2 1.57079632679489661923
#define M_PI_4 0.78539816339744830962
#define M_1_PI 0.31830988618379067154
#define M_2_PI 0.63661977236758134308
#define M_2_SQRTPI 1.12837916709551257390
#define M_SQRT2 1.41421356237309504880
#define M_SQRT1_2 0.70710678118654752440

#define __HX_MATH1(name) double name(double x); float name##f(float x); long double name##l(long double x);
#define __HX_MATH2(name) double name(double x, double y); float name##f(float x, float y); long double name##l(long double x, long double y);

__HX_MATH1(acos) __HX_MATH1(asin) __HX_MATH1(atan) __HX_MATH1(cos) __HX_MATH1(sin) __HX_MATH1(tan)
__HX_MATH1(sinh) __HX_MATH1(cosh) __HX_MATH1(tanh) __HX_MATH1(asinh) __HX_MATH1(acosh) __HX_MATH1(atanh)
__HX_MATH1(exp) __HX_MATH1(exp2) __HX_MATH1(expm1) __HX_MATH1(log) __HX_MATH1(log2) __HX_MATH1(log10)
__HX_MATH1(log1p) __HX_MATH1(logb) __HX_MATH1(sqrt) __HX_MATH1(cbrt) __HX_MATH1(fabs) __HX_MATH1(ceil)
__HX_MATH1(floor) __HX_MATH1(trunc) __HX_MATH1(round) __HX_MATH1(rint) __HX_MATH1(nearbyint)
__HX_MATH1(roundeven) __HX_MATH1(exp10) __HX_MATH1(erf) __HX_MATH1(erfc) __HX_MATH1(tgamma) __HX_MATH1(lgamma)
__HX_MATH2(atan2) __HX_MATH2(pow) __HX_MATH2(hypot) __HX_MATH2(fmod) __HX_MATH2(remainder)
double fmaximum(double x, double y);
double fminimum(double x, double y);
double fmaximum_num(double x, double y);
double fminimum_num(double x, double y);
float fmaximumf(float x, float y);
float fminimumf(float x, float y);
float fmaximum_numf(float x, float y);
float fminimum_numf(float x, float y);
__HX_MATH2(fmin) __HX_MATH2(fmax) __HX_MATH2(fdim) __HX_MATH2(copysign) __HX_MATH2(nextafter)

#undef __HX_MATH1
#undef __HX_MATH2

double ldexp(double x, int n);
float ldexpf(float x, int n);
double scalbn(double x, int n);
float scalbnf(float x, int n);
double scalbln(double x, long n);
float scalblnf(float x, long n);
int ilogb(double x);
int ilogbf(float x);
long lround(double x);
long lroundf(float x);
long long llround(double x);
long long llroundf(float x);
long lrint(double x);
long lrintf(float x);
long long llrint(double x);
long long llrintf(float x);
double frexp(double x, int *exponent);
float frexpf(float x, int *exponent);
double modf(double x, double *whole);
float modff(float x, float *whole);
void sincos(double x, double *sine, double *cosine);
void sincosf(float x, float *sine, float *cosine);
extern int signgam;

#define FP_LLOGB0 (-__LONG_MAX__)
#define FP_LLOGBNAN __LONG_MAX__

long double ldexpl(long double x, int n);
long double scalbnl(long double x, int n);
long double scalblnl(long double x, long n);
int ilogbl(long double x);
long lroundl(long double x);
long long llroundl(long double x);
long lrintl(long double x);
long long llrintl(long double x);
long double frexpl(long double x, int *exponent);
long double modfl(long double x, long double *whole);
void sincosl(long double x, long double *sine, long double *cosine);
long double remquol(long double x, long double y, int *quotient);
long double fmal(long double a, long double b, long double c);
long double nanl(const char *tag);
long double lgammal_r(long double x, int *sign);
long double nexttowardl(long double x, long double y);
double nexttoward(double x, long double y);
float nexttowardf(float x, long double y);
double remquo(double x, double y, int *quotient);
float remquof(float x, float y, int *quotient);
double nextup(double x);
float nextupf(float x);
long double nextupl(long double x);
long double nextdownl(long double x);
long llogbl(long double x);
long double fmaximuml(long double x, long double y);
long double fminimuml(long double x, long double y);
long double fmaximum_numl(long double x, long double y);
long double fminimum_numl(long double x, long double y);
double sinpi(double x);
float sinpif(float x);
double cospi(double x);
float cospif(float x);
double tanpi(double x);
float tanpif(float x);
double acospi(double x);
float acospif(float x);
double asinpi(double x);
float asinpif(float x);
double atanpi(double x);
float atanpif(float x);
double exp2m1(double x);
float exp2m1f(float x);
double exp10m1(double x);
float exp10m1f(float x);
double log2p1(double x);
float log2p1f(float x);
double log10p1(double x);
float log10p1f(float x);
double logp1(double x);
float logp1f(float x);
double rsqrt(double x);
float rsqrtf(float x);
double atan2pi(double y, double x);
float atan2pif(float y, float x);
double powr(double x, double y);
float powrf(float x, float y);
double fmaximum_mag(double x, double y);
float fmaximum_magf(float x, float y);
double fminimum_mag(double x, double y);
float fminimum_magf(float x, float y);
double fmaximum_mag_num(double x, double y);
float fmaximum_mag_numf(float x, float y);
double fminimum_mag_num(double x, double y);
float fminimum_mag_numf(float x, float y);
double compoundn(double x, long long n);
float compoundnf(float x, long long n);
double pown(double x, long long n);
float pownf(float x, long long n);
double rootn(double x, long long n);
float rootnf(float x, long long n);
int canonicalize(double *out, const double *x);
int canonicalizef(float *out, const float *x);
int totalorder(const double *x, const double *y);
int totalorderf(const float *x, const float *y);
int totalordermag(const double *x, const double *y);
int totalordermagf(const float *x, const float *y);
double nextdown(double x);
float nextdownf(float x);
long llogb(double x);
long llogbf(float x);
double scalb(double x, double by);
float scalbf(float x, float by);
double j0(double x);
float j0f(float x);
double j1(double x);
float j1f(float x);
double jn(int order, double x);
float jnf(int order, float x);
double y0(double x);
float y0f(float x);
double y1(double x);
float y1f(float x);
double yn(int order, double x);
float ynf(int order, float x);
float significandf(float x);
float gammaf(float x);
double gamma_r(double x, int *sign);
float gammaf_r(float x, int *sign);

double pow10(double x);
float pow10f(float x);
double gamma(double x);
double drem(double x, double y);
float dremf(float x, float y);
int finite(double x);
int finitef(float x);
double significand(double x);
double lgamma_r(double x, int *sign);
float lgammaf_r(float x, int *sign);
double fma(double a, double b, double c);
float fmaf(float a, float b, float c);
double nan(const char *tag);
float nanf(const char *tag);

__END_DECLS

#endif
