#define _GNU_SOURCE

#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <string.h>
#include <sys/types.h>

#if defined(__APPLE__)
#define WRAPPED_SYMBOL(name) cadaver_##name
#define READ_MODE(arguments) ((mode_t)va_arg(arguments, int))
#define DYLD_INTERPOSE(replacement, replacee) \
    __attribute__((used)) static struct { \
        const void *replacement; \
        const void *replacee; \
    } interpose_##replacee __attribute__((section("__DATA,__interpose"))) = { \
        (const void *)(unsigned long)&replacement, \
        (const void *)(unsigned long)&replacee \
    }
#else
#define WRAPPED_SYMBOL(name) name
#define READ_MODE(arguments) va_arg(arguments, mode_t)
#endif

static void *next_symbol(const char *name)
{
#if defined(__APPLE__)
    static void *system_library;

    if (system_library == NULL) {
        system_library = dlopen("/usr/lib/libSystem.B.dylib", RTLD_LAZY);
    }
    if (strcmp(name, "open") == 0) {
        name = "open$NOCANCEL";
    } else if (strcmp(name, "openat") == 0) {
        name = "openat$NOCANCEL";
    }
    return system_library == NULL ? NULL : dlsym(system_library, name);
#else
    return dlsym(RTLD_NEXT, name);
#endif
}

static int is_edit_temp_create(const char *path, int flags)
{
    static const char prefix[] = "/tmp/cadaver-edit-";
    static const char rust_prefix[] = "/cadaver-rs-edit-";

    return (flags & O_CREAT) != 0
        && path != NULL
        && (strncmp(path, prefix, sizeof(prefix) - 1) == 0
            || strstr(path, rust_prefix) != NULL);
}

int WRAPPED_SYMBOL(open)(const char *path, int flags, ...)
{
    static int (*next_open)(const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = READ_MODE(arguments);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_open == NULL) {
        next_open = next_symbol("open");
    }
    if ((flags & O_CREAT) != 0) {
        return next_open(path, flags, mode);
    }
    return next_open(path, flags);
}

int WRAPPED_SYMBOL(open64)(const char *path, int flags, ...)
{
    static int (*next_open64)(const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = READ_MODE(arguments);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_open64 == NULL) {
        next_open64 = next_symbol("open64");
    }
    if ((flags & O_CREAT) != 0) {
        return next_open64(path, flags, mode);
    }
    return next_open64(path, flags);
}

int WRAPPED_SYMBOL(openat)(int directory, const char *path, int flags, ...)
{
    static int (*next_openat)(int, const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = READ_MODE(arguments);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_openat == NULL) {
        next_openat = next_symbol("openat");
    }
    if ((flags & O_CREAT) != 0) {
        return next_openat(directory, path, flags, mode);
    }
    return next_openat(directory, path, flags);
}

int WRAPPED_SYMBOL(openat64)(int directory, const char *path, int flags, ...)
{
    static int (*next_openat64)(int, const char *, int, ...);
    mode_t mode = 0;

    if ((flags & O_CREAT) != 0) {
        va_list arguments;
        va_start(arguments, flags);
        mode = READ_MODE(arguments);
        va_end(arguments);
    }
    if (is_edit_temp_create(path, flags)) {
        errno = EMFILE;
        return -1;
    }
    if (next_openat64 == NULL) {
        next_openat64 = next_symbol("openat64");
    }
    if ((flags & O_CREAT) != 0) {
        return next_openat64(directory, path, flags, mode);
    }
    return next_openat64(directory, path, flags);
}

#if defined(__APPLE__)
DYLD_INTERPOSE(cadaver_open, open);
DYLD_INTERPOSE(cadaver_openat, openat);
#endif
