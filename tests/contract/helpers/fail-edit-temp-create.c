#define _GNU_SOURCE

#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <string.h>
#include <sys/types.h>

static int is_edit_temp_create(const char *path, int flags)
{
    static const char prefix[] = "/tmp/cadaver-edit-";

    return (flags & O_CREAT) != 0
        && path != NULL
        && strncmp(path, prefix, sizeof(prefix) - 1) == 0;
}

int open(const char *path, int flags, ...)
{
    static int (*next_open)(const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = va_arg(arguments, mode_t);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_open == NULL) {
        next_open = dlsym(RTLD_NEXT, "open");
    }
    if ((flags & O_CREAT) != 0) {
        return next_open(path, flags, mode);
    }
    return next_open(path, flags);
}

int open64(const char *path, int flags, ...)
{
    static int (*next_open64)(const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = va_arg(arguments, mode_t);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_open64 == NULL) {
        next_open64 = dlsym(RTLD_NEXT, "open64");
    }
    if ((flags & O_CREAT) != 0) {
        return next_open64(path, flags, mode);
    }
    return next_open64(path, flags);
}

int openat(int directory, const char *path, int flags, ...)
{
    static int (*next_openat)(int, const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = va_arg(arguments, mode_t);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_openat == NULL) {
        next_openat = dlsym(RTLD_NEXT, "openat");
    }
    if ((flags & O_CREAT) != 0) {
        return next_openat(directory, path, flags, mode);
    }
    return next_openat(directory, path, flags);
}

int openat64(int directory, const char *path, int flags, ...)
{
    static int (*next_openat64)(int, const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = va_arg(arguments, mode_t);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_openat64 == NULL) {
        next_openat64 = dlsym(RTLD_NEXT, "openat64");
    }
    if ((flags & O_CREAT) != 0) {
        return next_openat64(directory, path, flags, mode);
    }
    return next_openat64(directory, path, flags);
}
