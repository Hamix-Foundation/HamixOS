#define STATIC_TLS_BYTES 8192

#if defined(__x86_64__)
#define RESERVE_SECTION ".tbss.hx_static_tls"
#else
#define RESERVE_SECTION ".tdata.hx_static_tls"
#endif

__attribute__((section(RESERVE_SECTION), aligned(64))) _Thread_local char hx_static_tls[STATIC_TLS_BYTES];
