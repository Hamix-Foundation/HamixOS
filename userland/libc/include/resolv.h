#ifndef _RESOLV_H_
#define _RESOLV_H_

#include <arpa/nameser.h>
#include <netinet/in.h>
#include <sys/cdefs.h>

#define MAXNS 3
#define MAXDNSRCH 6
#define RES_INIT 0x1
#define RES_USEVC 0x8
#define RES_RECURSE 0x40
#define RES_DEFNAMES 0x80
#define RES_DNSRCH 0x200
#define RES_DEFAULT (RES_RECURSE | RES_DEFNAMES | RES_DNSRCH)
#define _PATH_RESCONF "/etc/resolv.conf"

struct __res_state {
	int retrans;
	int retry;
	unsigned long options;
	int nscount;
	unsigned ndots;
	unsigned short id;
	struct sockaddr_in nsaddr_list[MAXNS];
	char *dnsrch[MAXDNSRCH + 1];
	char defdname[256];
};
typedef struct __res_state *res_state;
#define nsaddr nsaddr_list[0]

__BEGIN_DECLS

struct __res_state *__res_state(void);
#define _res (*__res_state())

int res_init(void);
int res_query(const char *name, int klass, int type, unsigned char *answer, int room);
int res_search(const char *name, int klass, int type, unsigned char *answer, int room);
int res_querydomain(const char *name, const char *domain, int klass, int type, unsigned char *answer, int room);
int res_mkquery(int operation, const char *name, int klass, int type, const unsigned char *data, int length,
                const unsigned char *record, unsigned char *query, int room);
int res_send(const unsigned char *query, int length, unsigned char *answer, int room);
int res_ninit(res_state state);
void res_nclose(res_state state);
void res_ndestroy(res_state state);
int res_nquery(res_state state, const char *name, int klass, int type, unsigned char *answer, int room);
int res_nsearch(res_state state, const char *name, int klass, int type, unsigned char *answer, int room);
int res_nmkquery(res_state state, int operation, const char *name, int klass, int type, const unsigned char *data,
                 int length, const unsigned char *record, unsigned char *query, int room);
int res_nsend(res_state state, const unsigned char *query, int length, unsigned char *answer, int room);

int dn_expand(const unsigned char *message, const unsigned char *end, const unsigned char *name, char *out, int room);
int dn_comp(const char *name, unsigned char *out, int room, unsigned char **names, unsigned char **last);
int dn_skipname(const unsigned char *name, const unsigned char *end);

#define __b64_ntop b64_ntop
#define __b64_pton b64_pton
int b64_ntop(const unsigned char *data, size_t length, char *out, size_t size);
int b64_pton(const char *text, unsigned char *out, size_t size);

__END_DECLS

#endif
