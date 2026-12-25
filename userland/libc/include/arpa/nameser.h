#ifndef _ARPA_NAMESER_H_
#define _ARPA_NAMESER_H_

#include <sys/cdefs.h>
#include <sys/types.h>

#define NS_PACKETSZ 512
#define NS_MAXDNAME 1025
#define NS_MAXCDNAME 255
#define NS_MAXLABEL 63
#define NS_HFIXEDSZ 12
#define NS_QFIXEDSZ 4
#define NS_RRFIXEDSZ 10
#define NS_INT32SZ 4
#define NS_INT16SZ 2
#define NS_INADDRSZ 4
#define NS_IN6ADDRSZ 16
#define NS_CMPRSFLGS 0xc0
#define NS_DEFAULTPORT 53

#define PACKETSZ NS_PACKETSZ
#define MAXDNAME NS_MAXDNAME
#define MAXCDNAME NS_MAXCDNAME
#define MAXLABEL NS_MAXLABEL
#define HFIXEDSZ NS_HFIXEDSZ
#define QFIXEDSZ NS_QFIXEDSZ
#define RRFIXEDSZ NS_RRFIXEDSZ
#define INT32SZ NS_INT32SZ
#define INT16SZ NS_INT16SZ
#define INDIR_MASK NS_CMPRSFLGS
#define NAMESERVER_PORT NS_DEFAULTPORT

enum { C_IN = 1, C_CHAOS = 3, C_HS = 4, C_NONE = 254, C_ANY = 255 };
enum {
	T_A = 1,
	T_NS = 2,
	T_CNAME = 5,
	T_SOA = 6,
	T_PTR = 12,
	T_HINFO = 13,
	T_MX = 15,
	T_TXT = 16,
	T_AAAA = 28,
	T_SRV = 33,
	T_NAPTR = 35,
	T_OPT = 41,
	T_ANY = 255
};

typedef enum { ns_s_qd = 0, ns_s_an = 1, ns_s_ns = 2, ns_s_ar = 3, ns_s_max = 4 } ns_sect;
#define ns_s_zn ns_s_qd
#define ns_s_pr ns_s_an
#define ns_s_ud ns_s_ns

typedef enum { ns_o_query = 0, ns_o_iquery = 1, ns_o_status = 2, ns_o_notify = 4, ns_o_update = 5 } ns_opcode;

typedef enum {
	ns_r_noerror = 0,
	ns_r_formerr = 1,
	ns_r_servfail = 2,
	ns_r_nxdomain = 3,
	ns_r_notimpl = 4,
	ns_r_refused = 5
} ns_rcode;

typedef enum { ns_c_invalid = 0, ns_c_in = 1, ns_c_chaos = 3, ns_c_hs = 4, ns_c_none = 254, ns_c_any = 255 } ns_class;

typedef enum {
	ns_t_invalid = 0,
	ns_t_a = 1,
	ns_t_ns = 2,
	ns_t_cname = 5,
	ns_t_soa = 6,
	ns_t_ptr = 12,
	ns_t_hinfo = 13,
	ns_t_mx = 15,
	ns_t_txt = 16,
	ns_t_aaaa = 28,
	ns_t_srv = 33,
	ns_t_naptr = 35,
	ns_t_opt = 41,
	ns_t_ds = 43,
	ns_t_sshfp = 44,
	ns_t_rrsig = 46,
	ns_t_dnskey = 48,
	ns_t_tlsa = 52,
	ns_t_any = 255
} ns_type;

#define QUERY ns_o_query
#define NOERROR ns_r_noerror
#define FORMERR ns_r_formerr
#define SERVFAIL ns_r_servfail
#define NXDOMAIN ns_r_nxdomain
#define NOTIMP ns_r_notimpl
#define REFUSED ns_r_refused

typedef struct {
	unsigned id : 16;
	unsigned rd : 1;
	unsigned tc : 1;
	unsigned aa : 1;
	unsigned opcode : 4;
	unsigned qr : 1;
	unsigned rcode : 4;
	unsigned cd : 1;
	unsigned ad : 1;
	unsigned unused : 1;
	unsigned ra : 1;
	unsigned qdcount : 16;
	unsigned ancount : 16;
	unsigned nscount : 16;
	unsigned arcount : 16;
} HEADER;

typedef struct {
	const unsigned char *_msg;
	const unsigned char *_eom;
	uint16_t _id;
	uint16_t _flags;
	uint16_t _counts[ns_s_max];
	const unsigned char *_sections[ns_s_max];
} ns_msg;

typedef struct {
	char name[NS_MAXDNAME];
	uint16_t type;
	uint16_t rr_class;
	uint32_t ttl;
	uint16_t rdlength;
	const unsigned char *rdata;
} ns_rr;

typedef enum { ns_f_qr, ns_f_opcode, ns_f_aa, ns_f_tc, ns_f_rd, ns_f_ra, ns_f_z, ns_f_ad, ns_f_cd, ns_f_rcode } ns_flag;

#define ns_msg_id(message) ((message)._id + 0)
#define ns_msg_base(message) ((message)._msg + 0)
#define ns_msg_end(message) ((message)._eom + 0)
#define ns_msg_size(message) ((message)._eom - (message)._msg)
#define ns_msg_count(message, section) ((message)._counts[section] + 0)
#define ns_rr_name(record) (((record).name[0] != '\0') ? (record).name : ".")
#define ns_rr_type(record) ((ns_type)((record).type + 0))
#define ns_rr_class(record) ((ns_class)((record).rr_class + 0))
#define ns_rr_ttl(record) ((record).ttl + 0)
#define ns_rr_rdlen(record) ((record).rdlength + 0)
#define ns_rr_rdata(record) ((record).rdata + 0)

__BEGIN_DECLS

int ns_initparse(const unsigned char *message, int length, ns_msg *out);
int ns_parserr(ns_msg *message, ns_sect section, int number, ns_rr *out);
int ns_msg_getflag(ns_msg message, int flag);
int ns_name_uncompress(const unsigned char *message, const unsigned char *end, const unsigned char *name, char *out,
                       size_t room);
int ns_name_skip(const unsigned char **name, const unsigned char *end);

unsigned ns_get16(const unsigned char *from);
unsigned long ns_get32(const unsigned char *from);
void ns_put16(unsigned value, unsigned char *to);
void ns_put32(unsigned long value, unsigned char *to);

__END_DECLS

#define NS_GET16(value, from) ((value) = ns_get16(from), (void)((from) += NS_INT16SZ))
#define NS_GET32(value, from) ((value) = ns_get32(from), (void)((from) += NS_INT32SZ))
#define NS_PUT16(value, to) (ns_put16((value), (to)), (void)((to) += NS_INT16SZ))
#define NS_PUT32(value, to) (ns_put32((value), (to)), (void)((to) += NS_INT32SZ))
#define GETSHORT NS_GET16
#define GETLONG NS_GET32
#define PUTSHORT NS_PUT16
#define PUTLONG NS_PUT32

#endif
