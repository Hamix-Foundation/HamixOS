#ifndef _NETINET_IN_H_
#define _NETINET_IN_H_

#include <sys/cdefs.h>
#include <stdint.h>
#include <sys/socket.h>

__BEGIN_DECLS

typedef uint32_t in_addr_t;
typedef uint16_t in_port_t;

struct in_addr {
	in_addr_t s_addr;
};

struct sockaddr_in {
	uint8_t sin_len;
	sa_family_t sin_family;
	in_port_t sin_port;
	struct in_addr sin_addr;
	char sin_zero[8];
};

struct in6_addr {
	union {
		uint8_t __u6_addr8[16];
		uint16_t __u6_addr16[8];
		uint32_t __u6_addr32[4];
	} __u6_addr;
};
#define s6_addr __u6_addr.__u6_addr8

struct sockaddr_in6 {
	uint8_t sin6_len;
	sa_family_t sin6_family;
	in_port_t sin6_port;
	uint32_t sin6_flowinfo;
	struct in6_addr sin6_addr;
	uint32_t sin6_scope_id;
};

struct ip_mreq {
	struct in_addr imr_multiaddr;
	struct in_addr imr_interface;
};

struct ipv6_mreq {
	struct in6_addr ipv6mr_multiaddr;
	unsigned ipv6mr_interface;
};

#define IPPROTO_IP 0
#define IPPROTO_ICMP 1
#define IPPROTO_TCP 6
#define IPPROTO_UDP 17
#define IPPROTO_IPV6 41
#define IPPROTO_ICMPV6 58
#define IPPROTO_RAW 255

#define INADDR_ANY ((in_addr_t)0x00000000)
#define INADDR_BROADCAST ((in_addr_t)0xffffffff)
#define INADDR_NONE ((in_addr_t)0xffffffff)
#define INADDR_LOOPBACK ((in_addr_t)0x7f000001)
#define INET_ADDRSTRLEN 16
#define INET6_ADDRSTRLEN 46

#define IP_TOS 3
#define IP_TTL 4
#define IP_MULTICAST_IF 9
#define IP_MULTICAST_TTL 10
#define IP_MULTICAST_LOOP 11
#define IP_ADD_MEMBERSHIP 12
#define IP_DROP_MEMBERSHIP 13
#define IPV6_UNICAST_HOPS 4
#define IPV6_MULTICAST_IF 9
#define IPV6_MULTICAST_HOPS 10
#define IPV6_MULTICAST_LOOP 11
#define IPV6_JOIN_GROUP 12
#define IPV6_LEAVE_GROUP 13
#define IPV6_V6ONLY 27

extern const struct in6_addr in6addr_any;
extern const struct in6_addr in6addr_loopback;

#define IPPORT_RESERVED 1024

#define IN6_IS_ADDR_UNSPECIFIED(a) (((const unsigned char *)(a))[0] == 0 && ((const unsigned char *)(a))[1] == 0 && ((const unsigned char *)(a))[2] == 0 && ((const unsigned char *)(a))[3] == 0 && ((const unsigned char *)(a))[4] == 0 && ((const unsigned char *)(a))[5] == 0 && ((const unsigned char *)(a))[6] == 0 && ((const unsigned char *)(a))[7] == 0 && ((const unsigned char *)(a))[8] == 0 && ((const unsigned char *)(a))[9] == 0 && ((const unsigned char *)(a))[10] == 0 && ((const unsigned char *)(a))[11] == 0 && ((const unsigned char *)(a))[12] == 0 && ((const unsigned char *)(a))[13] == 0 && ((const unsigned char *)(a))[14] == 0 && ((const unsigned char *)(a))[15] == 0)
#define IN6_IS_ADDR_LOOPBACK(a) (((const unsigned char *)(a))[0] == 0 && ((const unsigned char *)(a))[1] == 0 && ((const unsigned char *)(a))[2] == 0 && ((const unsigned char *)(a))[3] == 0 && ((const unsigned char *)(a))[4] == 0 && ((const unsigned char *)(a))[5] == 0 && ((const unsigned char *)(a))[6] == 0 && ((const unsigned char *)(a))[7] == 0 && ((const unsigned char *)(a))[8] == 0 && ((const unsigned char *)(a))[9] == 0 && ((const unsigned char *)(a))[10] == 0 && ((const unsigned char *)(a))[11] == 0 && ((const unsigned char *)(a))[12] == 0 && ((const unsigned char *)(a))[13] == 0 && ((const unsigned char *)(a))[14] == 0 && ((const unsigned char *)(a))[15] == 1)
#define IN6_IS_ADDR_MULTICAST(a) (((const unsigned char *)(a))[0] == 0xff)
#define IN6_IS_ADDR_LINKLOCAL(a) (((const unsigned char *)(a))[0] == 0xfe && (((const unsigned char *)(a))[1] & 0xc0) == 0x80)
#define IN6_IS_ADDR_SITELOCAL(a) (((const unsigned char *)(a))[0] == 0xfe && (((const unsigned char *)(a))[1] & 0xc0) == 0xc0)
#define IN6_IS_ADDR_V4MAPPED(a) (((const unsigned char *)(a))[0] == 0 && ((const unsigned char *)(a))[1] == 0 && ((const unsigned char *)(a))[2] == 0 && ((const unsigned char *)(a))[3] == 0 && ((const unsigned char *)(a))[4] == 0 && ((const unsigned char *)(a))[5] == 0 && ((const unsigned char *)(a))[6] == 0 && ((const unsigned char *)(a))[7] == 0 && ((const unsigned char *)(a))[8] == 0 && ((const unsigned char *)(a))[9] == 0 && ((const unsigned char *)(a))[10] == 0xff && ((const unsigned char *)(a))[11] == 0xff)
#define IN6_IS_ADDR_V4COMPAT(a) (((const unsigned char *)(a))[0] == 0 && ((const unsigned char *)(a))[1] == 0 && ((const unsigned char *)(a))[2] == 0 && ((const unsigned char *)(a))[3] == 0 && ((const unsigned char *)(a))[4] == 0 && ((const unsigned char *)(a))[5] == 0 && ((const unsigned char *)(a))[6] == 0 && ((const unsigned char *)(a))[7] == 0 && ((const unsigned char *)(a))[8] == 0 && ((const unsigned char *)(a))[9] == 0 && ((const unsigned char *)(a))[10] == 0 && ((const unsigned char *)(a))[11] == 0 && (((const unsigned char *)(a))[12] != 0 || ((const unsigned char *)(a))[13] != 0 || ((const unsigned char *)(a))[14] != 0 || ((const unsigned char *)(a))[15] > 1))
#define IN6_IS_ADDR_MC_NODELOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (((const unsigned char *)(a))[1] & 0x0f) == 0x01)
#define IN6_IS_ADDR_MC_LINKLOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (((const unsigned char *)(a))[1] & 0x0f) == 0x02)
#define IN6_IS_ADDR_MC_SITELOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (((const unsigned char *)(a))[1] & 0x0f) == 0x05)
#define IN6_IS_ADDR_MC_ORGLOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && (((const unsigned char *)(a))[1] & 0x0f) == 0x08)
#define IN6_IS_ADDR_MC_GLOBAL(a) (IN6_IS_ADDR_MULTICAST(a) && (((const unsigned char *)(a))[1] & 0x0f) == 0x0e)
#define IN6ADDR_ANY_INIT {{{0}}}
#define IN6ADDR_LOOPBACK_INIT {{{0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1}}}

uint32_t htonl(uint32_t v);
uint16_t htons(uint16_t v);
uint32_t ntohl(uint32_t v);
uint16_t ntohs(uint16_t v);

struct sockaddr_in;
int bindresvport(int fd, struct sockaddr_in *address);

__END_DECLS

#endif
