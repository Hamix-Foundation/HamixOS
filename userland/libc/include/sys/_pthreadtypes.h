#ifndef _SYS__PTHREADTYPES_H_
#define _SYS__PTHREADTYPES_H_

#include <stddef.h>
#include <stdint.h>

typedef uintptr_t pthread_t;
typedef int pthread_key_t;
typedef int pthread_once_t;
typedef unsigned pthread_spinlock_t;

typedef struct {
    unsigned __state;
    int __type;
    uintptr_t __owner;
    unsigned __count;
    unsigned __spare[3];
} pthread_mutex_t;

typedef struct {
    int __type;
    int __shared;
} pthread_mutexattr_t;

typedef struct {
    unsigned __sequence;
    int __clock;
    unsigned __spare[6];
} pthread_cond_t;

typedef struct {
    int __clock;
    int __shared;
} pthread_condattr_t;

typedef struct {
    unsigned __state;
    unsigned __waiters;
    uintptr_t __writer;
    unsigned __spare[4];
} pthread_rwlock_t;

typedef struct {
    int __shared;
    int __spare;
} pthread_rwlockattr_t;

typedef struct {
    pthread_mutex_t __lock;
    unsigned __limit;
    unsigned __waiting;
    unsigned __generation;
    unsigned __spare;
} pthread_barrier_t;

typedef struct {
    int __shared;
} pthread_barrierattr_t;

typedef struct {
    size_t __stack_size;
    int __detach_state;
    int __inherit;
    void *__stack_address;
} pthread_attr_t;

#endif
