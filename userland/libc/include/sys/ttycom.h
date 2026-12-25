#ifndef _SYS_TTYCOM_H_
#define _SYS_TTYCOM_H_

#include <sys/ioccom.h>
#include <termios.h>

#define TIOCGWINSZ 0x40087468UL
#define TIOCSWINSZ 0x80087467UL
#define TIOCSCTTY 0x20007461UL
#define TIOCGPGRP 0x40047477UL
#define TIOCSPGRP 0x80047476UL
#define TIOCOUTQ 0x40047473UL

#endif
