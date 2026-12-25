/* Checks src/pen.rs on the computer, the way Mir uses it: the library is preloaded, libinput is loaded
 * privately, and the four functions are looked up by name. Devices are simulated. Run by tests/run. */
#define _GNU_SOURCE
#include <assert.h>
#include <dlfcn.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <linux/input.h>

struct dev { const char *name, *sysname; };
struct touch { struct dev *dev; };
#ifdef FAKE_LIBINPUT
void *libinput_event_touch_get_base_event(struct touch *t) { return t; }
void *libinput_event_get_device(struct touch *t) { return t->dev; }
const char *libinput_device_get_name(struct dev *d) { return d->name; }
const char *libinput_device_get_sysname(struct dev *d) { return d->sysname; }
#else
static int value, maximum = 4095, opened, closed, fail;
static char last[64];
int open(const char *path, int flags, ...) { snprintf(last, sizeof last, "%s", path); return 100 + opened++; }
int close(int fd) { closed++; return 0; }
int ioctl(int fd, unsigned long request, ...) {
    va_list a; va_start(a, request); struct input_absinfo *i = va_arg(a, void *); va_end(a);
    assert(request == EVIOCGABS(ABS_PRESSURE) && fd == 100 + opened - 1);
    if (fail) return -1;
    *i = (struct input_absinfo){ .value = value, .maximum = maximum };
    return 0;
}
static int near(double a, double b) { return a - b < 1e-6 && b - a < 1e-6; }
int main(void) {
    double (*pressure)(struct touch *) = dlsym(RTLD_DEFAULT, "libinput_event_touch_get_pressure");
    double (*major)(struct touch *, unsigned, unsigned) = dlsym(RTLD_DEFAULT, "libinput_event_touch_get_major_transformed");
    double (*minor)(struct touch *, unsigned, unsigned) = dlsym(RTLD_DEFAULT, "libinput_event_touch_get_minor_transformed");
    double (*angle)(struct touch *) = dlsym(RTLD_DEFAULT, "libinput_event_touch_get_orientation");
    assert(pressure && major && minor && angle);
    struct dev finger = { "goodix_ts", "event5" }, pen = { "blanc-pen", "event27" };
    struct touch f = { &finger }, p = { &pen };
    assert(near(pressure(&p), 0.8));                     /* libinput is not there yet */
    assert(dlopen("libinput.so.10", RTLD_NOW | RTLD_LOCAL));
    assert(near(pressure(&f), 0.8) && !opened);          /* fingers as before */
    assert(near(major(&f, 1, 1), 8) && near(minor(&f, 1, 1), 6) && near(angle(&f), 0));
    value = 4095; assert(near(pressure(&p) / 1.28 / 1.28, 1)); /* what an app sees */
    assert(!strcmp(last, "/dev/input/event27"));
    value = 0; assert(near(pressure(&p), 0));
    value = 1024; assert(near(pressure(&p) / 1.28 / 1.28, 1024 / 4095.));
    assert(opened == 1);                                  /* opened once */
    pen.sysname = "event8"; pressure(&p);                 /* the helper was restarted */
    assert(opened == 2 && closed == 1 && !strcmp(last, "/dev/input/event8"));
    fail = 1; assert(near(pressure(&p), 0.8) && closed == 2);
    fail = 0; pressure(&p); assert(opened == 3);
    maximum = 0; assert(near(pressure(&p), 0.8));         /* a pen without pressure */
    pen.sysname = "../../etc"; assert(near(pressure(&p), 0.8) && opened == 3);
    puts("pen pressure: ok");
}
#endif
