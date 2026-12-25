/* What hotplug.cpp needs around Mir's Android platform: the composer behind libhybris, fences, EGL and GL. */
#pragma once
#include <hybris/hwc2/hwc2_compatibility_layer.h>
#include <atomic>
#include <mutex>

void fail(char const* what) __attribute__((noreturn));

namespace composer
{
enum : hwc2_display_t { inner = 0, monitor = 1, cover = 5 };
/* The vendor's side of a display. A pulled monitor is gone before anybody has announced that. */
struct Port
{
    std::atomic<bool> there, on;
    std::atomic<int> width, height;
    std::atomic<int> frames; /* shown at the right size while switched on */
};
Port& port(hwc2_display_t);
void plug(int width, int height);
void announce(hwc2_display_t, bool connected, bool primary);
void vsync(hwc2_display_t);
void refresh(hwc2_display_t);
extern std::atomic<int> layers; /* not yet destroyed */
/* Call Mir back from inside its own calls, with the composer's lock held. */
extern std::atomic<bool> calls_back;
}
