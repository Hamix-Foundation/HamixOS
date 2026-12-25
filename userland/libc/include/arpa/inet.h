#ifndef _ARPA_INET_H_
#define _ARPA_INET_H_

#include <sys/cdefs.h>
#include <netinet/in.h>

__BEGIN_DECLS

int inet_pton(int family, const char *__restrict text, void *__restrict out);
const char *inet_ntop(int family, const void *__restrict source, char *__restrict out, socklen_t size);
int inet_aton(const char *text, struct in_addr *out);
in_addr_t inet_addr(const char *text);
char *inet_ntoa(struct in_addr address);
in_addr_t inet_network(const char *text);
struct in_addr inet_makeaddr(in_addr_t network, in_addr_t local);
in_addr_t inet_lnaof(struct in_addr address);
in_addr_t inet_netof(struct in_addr address);

char *inet_ntoa_r(struct in_addr address, char *out, socklen_t room);

char *inet_net_ntop(int family, const void *network, int bits, char *out, size_t size);
int inet_net_pton(int family, const char *text, void *out, size_t size);
char *inet_neta(in_addr_t network, char *out, size_t size);

__END_DECLS

#endif
