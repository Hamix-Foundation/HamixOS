#ifndef _NETDB_H_
#define _NETDB_H_

#include <sys/cdefs.h>
#include <netinet/in.h>
#include <sys/socket.h>

__BEGIN_DECLS

struct hostent {
	char *h_name;
	char **h_aliases;
	int h_addrtype;
	int h_length;
	char **h_addr_list;
};
#define h_addr h_addr_list[0]

struct servent {
	char *s_name;
	char **s_aliases;
	int s_port;
	char *s_proto;
};

struct protoent {
	char *p_name;
	char **p_aliases;
	int p_proto;
};

struct addrinfo {
	int ai_flags;
	int ai_family;
	int ai_socktype;
	int ai_protocol;
	socklen_t ai_addrlen;
	char *ai_canonname;
	struct sockaddr *ai_addr;
	struct addrinfo *ai_next;
};

#define AI_PASSIVE 0x00000001
#define AI_CANONNAME 0x00000002
#define AI_NUMERICHOST 0x00000004
#define AI_NUMERICSERV 0x00000008
#define AI_ALL 0x00000100
#define AI_ADDRCONFIG 0x00000400
#define AI_V4MAPPED 0x00000800

#define NI_MAXHOST 1025
#define NI_MAXSERV 32
#define NI_NOFQDN 0x00000001
#define NI_NUMERICHOST 0x00000002
#define NI_NAMEREQD 0x00000004
#define NI_NUMERICSERV 0x00000008
#define NI_DGRAM 0x00000010
#define NI_NUMERICSCOPE 0x00000020

#define IPPORT_RESERVED 1024

#define EAI_AGAIN 2
#define EAI_BADFLAGS 3
#define EAI_FAIL 4
#define EAI_FAMILY 5
#define EAI_MEMORY 6
#define EAI_NONAME 8
#define EAI_SERVICE 9
#define EAI_SOCKTYPE 10
#define EAI_SYSTEM 11
#define EAI_OVERFLOW 14

#define HOST_NOT_FOUND 1
#define TRY_AGAIN 2
#define NO_RECOVERY 3
#define NO_DATA 4

extern int h_errno;

int getservbyname_r(const char *name, const char *protocol, struct servent *out, char *buffer, size_t room,
                    struct servent **result);
int getservbyport_r(int port, const char *protocol, struct servent *out, char *buffer, size_t room,
                    struct servent **result);
int getprotobyname_r(const char *name, struct protoent *out, char *buffer, size_t room, struct protoent **result);
int getprotobynumber_r(int number, struct protoent *out, char *buffer, size_t room, struct protoent **result);

int getaddrinfo(const char *__restrict node, const char *__restrict service, const struct addrinfo *__restrict hints, struct addrinfo **__restrict out);
void freeaddrinfo(struct addrinfo *list);
const char *gai_strerror(int error);
int getnameinfo(const struct sockaddr *__restrict address, socklen_t len, char *__restrict host, socklen_t host_len, char *__restrict service, socklen_t service_len, int flags);
struct hostent *gethostbyname(const char *name);
struct hostent *gethostbyname2(const char *name, int family);
void herror(const char *prefix);
const char *hstrerror(int error);
struct hostent *gethostbyaddr(const void *address, socklen_t len, int family);
struct servent *getservbyname(const char *name, const char *protocol);
struct servent *getservbyport(int port, const char *protocol);
struct protoent *getprotobyname(const char *name);
struct protoent *getprotobynumber(int number);

void setservent(int stay_open);
struct servent *getservent(void);
void endservent(void);
void setprotoent(int stay_open);
struct protoent *getprotoent(void);
void endprotoent(void);

int gethostbyname_r(const char *name, struct hostent *out, char *buffer, size_t room, struct hostent **result,
    int *problem);
int gethostbyname2_r(const char *name, int family, struct hostent *out, char *buffer, size_t room,
    struct hostent **result, int *problem);
int gethostbyaddr_r(const void *address, socklen_t length, int family, struct hostent *out, char *buffer, size_t room,
    struct hostent **result, int *problem);
void sethostent(int stay_open);
void endhostent(void);
struct hostent *gethostent(void);

struct netent {
	char *n_name;
	char **n_aliases;
	int n_addrtype;
	uint32_t n_net;
};

void setnetent(int stay_open);
void endnetent(void);
struct netent *getnetent(void);
struct netent *getnetbyname(const char *name);
struct netent *getnetbyaddr(uint32_t number, int family);

__END_DECLS

#endif
