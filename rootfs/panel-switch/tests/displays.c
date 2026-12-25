/* Checks on the computer which displays reach Mir. The composer is simulated: it announces the inner
 * display and the cover while Mir registers, then monitors come and go. Run by tests/run. */
#define _GNU_SOURCE
#include <assert.h>
#include <dlfcn.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct listener { void *vsync; void (*hotplug)(struct listener *, int32_t, uint64_t, bool, bool); void *refresh; };
struct config { uint32_t id; uint64_t display; int32_t width, height; int64_t period; float x, y; };
enum { INNER = 0, COVER = 5, MONITOR = 1, SECOND = 2 };
#ifdef FAKE_HWC2
struct listener *composer;
static atomic_int changing; /* libhwc2 has no lock around its list of displays */
static void change(void) { assert(!changing++); usleep(300000); changing--; }
uint64_t *hwc2_compat_device_get_display_by_id(void *d, uint64_t id) { uint64_t *p = malloc(8); *p = id; return p; }
void hwc2_compat_device_on_hotplug(void *d, uint64_t id, bool c) { change(); }
struct config *hwc2_compat_display_get_active_config(uint64_t *d) {
    struct config *c = calloc(1, sizeof *c);
    c->display = *d; c->width = *d == COVER ? 1080 : *d == INNER ? 2484 : 1920; c->height = *d == COVER ? 2520 : *d == INNER ? 2232 : 1080;
    return c;
}
int hwc2_compat_display_set_power_mode(uint64_t *d, int m) { return 0; }
void *hwc2_compat_display_create_layer(uint64_t *d) { return NULL; }
void hwc2_compat_display_destroy_layer(uint64_t *d, void *l) {}
void hwc2_compat_device_register_callback(void *d, struct listener *l, int seq) {
    composer = l;
    l->hotplug(l, 0, INNER, true, true);
    const char *at_start = getenv("MONITOR") ?: "";
    if (!strcmp(at_start, "before cover")) l->hotplug(l, 0, MONITOR, true, true);
    l->hotplug(l, 0, COVER, true, true);
    if (!strcmp(at_start, "after cover")) l->hotplug(l, 0, MONITOR, true, true);
}
#else
static char seen[256];
static void hotplug(struct listener *l, int32_t seq, uint64_t id, bool connected, bool primary) {
    sprintf(seen + strlen(seen), "%c%d%s ", connected ? '+' : '-', (int)id, primary ? "p" : "");
}
static void expect(const char *what) {
    if (strcmp(seen, what)) { fprintf(stderr, "expected '%s', Mir heard '%s'\n", what, seen); exit(1); }
}
int main(void) {
    static struct listener mir = { .hotplug = hotplug };
    void *lib = dlopen("libhwc2.so.1", RTLD_NOW | RTLD_LOCAL);
    assert(lib);
    void (*reg)(void *, struct listener *, int) = dlsym(RTLD_DEFAULT, "hwc2_compat_device_register_callback");
    reg(&mir, &mir, 0);
    expect("+0p ");                                /* nothing but the inner display during the registration */
    struct listener *c = *(struct listener **)dlsym(lib, "composer");
    bool first = getenv("MONITOR");
    if (getenv("PICTURES")) {                      /* repeated only while the screen is on */
        int (*power)(uint64_t *, int) = dlsym(RTLD_DEFAULT, "hwc2_compat_display_set_power_mode");
        uint64_t inner = INNER;
        sleep(4); expect("+0p "); power(&inner, 2); sleep(3); power(&inner, 0); usleep(100000);
        size_t n = strlen(seen);
        assert(n >= 12 && n <= 20 && !strstr(seen, "5") && !strstr(seen, "-")); sleep(2); assert(strlen(seen) == n);
        puts("last picture again: ok");
        return 0;
    }
    if (!first) { sleep(4); expect("+0p "); c->hotplug(c, 0, MONITOR, true, true); }
    sleep(first ? 5 : 2);
    expect("+0p +1 ");                             /* external, although the composer says primary */
    c->hotplug(c, 0, SECOND, true, true); c->hotplug(c, 0, SECOND, false, true);
    c->hotplug(c, 0, COVER, true, true); c->hotplug(c, 0, INNER, false, true);
    c->hotplug(c, 0, MONITOR, false, true); c->hotplug(c, 0, MONITOR, true, true);
    sleep(5);
    expect("+0p +1 -1 +1 ");
    printf("displays%s%s: ok\n", first ? ", monitor at the start, " : "", first ? getenv("MONITOR") : "");
}
#endif
