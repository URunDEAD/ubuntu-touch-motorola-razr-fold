#include "fakes.h"
#include "graphic_buffer_allocator.h"
#include "android_native_buffer.h"
#include "device_quirks.h"
#include "sync_fence.h"
#include "mir/graphics/buffer_basic.h"
#include "mir/graphics/texture.h"
#include "mir/gl/tessellation_helpers.h"
#include "mir/gl/texture.h"
#include "mir/log.h"
#include "mir/shared_library.h"
#include "egl_sync_extensions.h"
#include <deviceinfo/deviceinfo.h>
#include <sync/sync.h>
#include <sys/eventfd.h>
#include <poll.h>
#include <cstdarg>
#include <cstring>
#include <map>
#include <set>
#include <unordered_map>

namespace mg = mir::graphics;
namespace mga = mir::graphics::android;

void fail(char const* what)
{
    fprintf(stderr, "FAILED: %s\n", what);
    abort();
}

/* Fences are eventfds: 1 is signalled, 0 is not. Nobody signals a pulled monitor's. */
static int new_fence(bool signalled) { return eventfd(signalled, EFD_CLOEXEC); }

extern "C" int __real_close(int);
extern "C" int __wrap_close(int fd)
{
    if (fd < 3) fail("something that was never a fence is closed");
    int const rc = __real_close(fd);
    if (rc) fail("a file was closed twice");
    return rc;
}
extern "C" int sync_wait(int fd, int timeout)
{
    pollfd p{fd, POLLIN, 0};
    if (poll(&p, 1, 0) == 1)
    {
        if (p.revents & POLLNVAL) fail("waiting for a closed fence");
        return 0;
    }
    if (timeout < 0) fail("waiting without a limit for a fence that never comes");
    poll(&p, 1, timeout);
    return -1;
}
extern "C" int sync_merge(char const*, int a, int b)
{
    return new_fence(!sync_wait(a, 0) && !sync_wait(b, 0));
}
extern "C" sync_fence_info_data* sync_fence_info(int fd)
{
    auto info = static_cast<sync_fence_info_data*>(calloc(1, sizeof(sync_fence_info_data)));
    info->status = !sync_wait(fd, 0);
    return info;
}
extern "C" void sync_fence_info_free(sync_fence_info_data* info) { free(info); }

/* libhybris' HWC2::Device. Its map has no lock there either. */
struct Display
{
    hwc2_display_t id;
    std::set<hwc2_compat_layer*> layers;
    ~Display();
};
struct hwc2_compat_device { std::unordered_map<hwc2_display_t, std::unique_ptr<Display>> displays; };
struct hwc2_compat_display { Display* self; };
struct hwc2_compat_layer
{
    Display* owner;
    ~hwc2_compat_layer() { if (owner) owner->layers.erase(this); }
};
Display::~Display() { for (auto l : layers) l->owner = nullptr; }

namespace composer
{
static std::recursive_mutex lock;
static HWC2EventListener* mir;
std::atomic<int> layers{0};
std::atomic<bool> calls_back{false};

Port& port(hwc2_display_t id)
{
    static Port ports[6];
    return ports[id];
}
void plug(int width, int height)
{
    auto& p = port(monitor);
    p.width = width;
    p.height = height;
    p.on = false;
    p.there = true;
}
void announce(hwc2_display_t d, bool connected, bool primary) { mir->on_hotplug_received(mir, 0, d, connected, primary); }
void vsync(hwc2_display_t d) { mir->on_vsync_received(mir, 0, d, 1); }
void refresh(hwc2_display_t d) { mir->on_refresh_received(mir, 0, d); }

/* One call to the composer. */
struct Call
{
    std::lock_guard<std::recursive_mutex> const locked{lock};
    Port& p;
    Call(Display const* d) : p(port(d->id))
    {
        static std::atomic<unsigned> n;
        if (!calls_back) return;
        if (++n % 7 == 0) vsync(d->id);
        if (n % 5 == 0) refresh(d->id);
    }
    hwc2_error_t result() const { return p.there ? HWC2_ERROR_NONE : HWC2_ERROR_BAD_DISPLAY; }
};
}
using composer::Call;

extern "C"
{
hwc2_compat_device_t* hwc2_compat_device_new(bool) { return new hwc2_compat_device; }
void hwc2_compat_device_register_callback(hwc2_compat_device_t*, HWC2EventListener* l, int)
{
    composer::mir = l;
    composer::announce(composer::inner, true, true);
}
void hwc2_compat_device_on_hotplug(hwc2_compat_device_t* d, hwc2_display_t id, bool connected)
{
    if (!connected) return;
    d->displays.erase(id);
    d->displays[id].reset(new Display{id, {}});
}
hwc2_compat_display_t* hwc2_compat_device_get_display_by_id(hwc2_compat_device_t* d, hwc2_display_t id)
{
    auto const it = d->displays.find(id);
    if (it == d->displays.end()) return nullptr;
    auto handle = static_cast<hwc2_compat_display*>(malloc(sizeof(hwc2_compat_display)));
    handle->self = it->second.get();
    return handle;
}
void hwc2_compat_device_destroy_display(hwc2_compat_device_t* d, hwc2_compat_display_t* handle)
{
    d->displays.erase(handle->self->id);
    free(handle);
}
HWC2DisplayConfig* hwc2_compat_display_get_active_config(hwc2_compat_display_t* d)
{
    Call c(d->self);
    if (c.result()) return nullptr;
    auto config = static_cast<HWC2DisplayConfig*>(calloc(1, sizeof(HWC2DisplayConfig)));
    *config = {0, d->self->id, c.p.width, c.p.height, 8333333, 400, 400};
    return config;
}
hwc2_error_t hwc2_compat_display_accept_changes(hwc2_compat_display_t* d) { return Call(d->self).result(); }
hwc2_compat_layer_t* hwc2_compat_display_create_layer(hwc2_compat_display_t* d)
{
    if (Call(d->self).result()) return nullptr;
    auto layer = new hwc2_compat_layer{d->self};
    d->self->layers.insert(layer);
    ++composer::layers;
    return layer;
}
void hwc2_compat_display_destroy_layer(hwc2_compat_display_t*, hwc2_compat_layer_t* l)
{
    delete l;
    --composer::layers;
}
hwc2_error_t hwc2_compat_display_validate(hwc2_compat_display_t* d, uint32_t* types, uint32_t* requests)
{
    *types = *requests = 0;
    return Call(d->self).result();
}
hwc2_error_t hwc2_compat_display_set_client_target(
    hwc2_compat_display_t* d, uint32_t, ANativeWindowBuffer* buffer, int32_t fence, android_dataspace_t)
{
    Call c(d->self);
    if (fence >= 0) close(fence);
    if (c.p.on && c.p.there && buffer->width == c.p.width && buffer->height == c.p.height) ++c.p.frames;
    return c.result();
}
hwc2_error_t hwc2_compat_display_present(hwc2_compat_display_t* d, int32_t* fence)
{
    Call c(d->self);
    *fence = c.result() ? -1 : new_fence(d->self->id != composer::monitor || c.p.frames % 4);
    return c.result();
}
hwc2_error_t hwc2_compat_display_set_power_mode(hwc2_compat_display_t* d, int mode)
{
    Call c(d->self);
    c.p.on = mode == HWC2_POWER_MODE_ON;
    return c.result();
}
hwc2_error_t hwc2_compat_display_set_vsync_enabled(hwc2_compat_display_t* d, int) { return Call(d->self).result(); }
static hwc2_error_t touch(hwc2_compat_layer_t* l) { return l->owner ? HWC2_ERROR_NONE : HWC2_ERROR_BAD_LAYER; }
hwc2_error_t hwc2_compat_layer_set_blend_mode(hwc2_compat_layer_t* l, int) { return touch(l); }
hwc2_error_t hwc2_compat_layer_set_composition_type(hwc2_compat_layer_t* l, int) { return touch(l); }
hwc2_error_t hwc2_compat_layer_set_display_frame(hwc2_compat_layer_t* l, int32_t, int32_t, int32_t, int32_t) { return touch(l); }
hwc2_error_t hwc2_compat_layer_set_source_crop(hwc2_compat_layer_t* l, float, float, float, float) { return touch(l); }
hwc2_error_t hwc2_compat_layer_set_visible_region(hwc2_compat_layer_t* l, int32_t, int32_t, int32_t, int32_t) { return touch(l); }
}

/* EGL: a swap takes a buffer from the window and gives it back drawn, with fences like a driver. */
static thread_local EGLContext current;
extern "C"
{
EGLDisplay eglGetDisplay(EGLNativeDisplayType) { return (EGLDisplay)1; }
EGLDisplay eglGetCurrentDisplay() { return (EGLDisplay)1; }
EGLBoolean eglInitialize(EGLDisplay, EGLint* major, EGLint* minor) { *major = 1; *minor = 4; return EGL_TRUE; }
EGLBoolean eglTerminate(EGLDisplay) { return EGL_TRUE; }
EGLint eglGetError() { return EGL_SUCCESS; }
EGLBoolean eglGetConfigs(EGLDisplay, EGLConfig*, EGLint, EGLint* n) { *n = 1; return EGL_TRUE; }
EGLBoolean eglChooseConfig(EGLDisplay, EGLint const*, EGLConfig* c, EGLint, EGLint* n) { *c = (EGLConfig)1; *n = 1; return EGL_TRUE; }
EGLBoolean eglGetConfigAttrib(EGLDisplay, EGLConfig, EGLint, EGLint* v) { *v = HAL_PIXEL_FORMAT_RGBA_8888; return EGL_TRUE; }
EGLContext eglCreateContext(EGLDisplay, EGLConfig, EGLContext, EGLint const*) { return new char; }
EGLBoolean eglDestroyContext(EGLDisplay, EGLContext c) { delete static_cast<char*>(c); return EGL_TRUE; }
EGLContext eglGetCurrentContext() { return current; }
EGLSurface eglGetCurrentSurface(EGLint) { return EGL_NO_SURFACE; }
EGLSurface eglCreatePbufferSurface(EGLDisplay, EGLConfig, EGLint const*) { return new ANativeWindow*{nullptr}; }
EGLSurface eglCreateWindowSurface(EGLDisplay, EGLConfig, EGLNativeWindowType w, EGLint const*) { return new ANativeWindow*{(ANativeWindow*)w}; }
EGLBoolean eglDestroySurface(EGLDisplay, EGLSurface s) { delete static_cast<ANativeWindow**>(s); return EGL_TRUE; }
EGLBoolean eglSurfaceAttrib(EGLDisplay, EGLSurface, EGLint, EGLint) { return EGL_TRUE; }
EGLBoolean eglSwapInterval(EGLDisplay, EGLint) { return EGL_TRUE; }
EGLBoolean eglMakeCurrent(EGLDisplay, EGLSurface, EGLSurface, EGLContext c) { current = c; return EGL_TRUE; }
EGLBoolean eglSwapBuffers(EGLDisplay, EGLSurface s)
{
    auto window = *static_cast<ANativeWindow**>(s);
    ANativeWindowBuffer* buffer;
    int fence = -1;
    if (window->dequeueBuffer(window, &buffer, &fence)) fail("no buffer to draw into");
    if (fence >= 0) close(fence);
    if (window->queueBuffer(window, buffer, new_fence(true))) fail("the window refused a picture");
    return EGL_TRUE;
}
GLint glGetAttribLocation(GLuint, GLchar const*) { return 0; }
GLint glGetUniformLocation(GLuint, GLchar const*) { return 0; }
void glUseProgram(GLuint) {}
void glUniform1i(GLint, GLint) {}
void glUniformMatrix4fv(GLint, GLsizei, GLboolean, GLfloat const*) {}
void glBindBuffer(GLenum, GLuint) {}
void glBlendFunc(GLenum, GLenum) {}
void glClear(GLbitfield) {}
void glClearColor(GLfloat, GLfloat, GLfloat, GLfloat) {}
void glColorMask(GLboolean, GLboolean, GLboolean, GLboolean) {}
void glDisable(GLenum) {}
void glEnable(GLenum) {}
void glDisableVertexAttribArray(GLuint) {}
void glEnableVertexAttribArray(GLuint) {}
void glDrawArrays(GLenum, GLint, GLsizei) {}
void glVertexAttribPointer(GLuint, GLint, GLenum, GLboolean, GLsizei, void const*) {}
}

namespace
{
struct Picture : mg::BufferBasic, mg::NativeBufferBase
{
    std::shared_ptr<mga::AndroidNativeBuffer> const native;
    Picture(std::shared_ptr<ANativeWindowBuffer> const& anwb) :
        native{std::make_shared<mga::AndroidNativeBuffer>(anwb, nullptr,
            std::make_shared<mga::SyncFence>(std::make_shared<mga::RealSyncFileOps>(), mir::Fd()), mga::BufferAccess::read)} {}
    std::shared_ptr<mg::NativeBuffer> native_buffer_handle() const override { return native; }
    mir::geometry::Size size() const override { return {native->anwb()->width, native->anwb()->height}; }
    MirPixelFormat pixel_format() const override { return mir_pixel_format_abgr_8888; }
    mg::NativeBufferBase* native_buffer_base() override { return this; }
};
}

std::shared_ptr<mg::Buffer> mga::GraphicBufferAllocator::alloc_framebuffer(geometry::Size size, MirPixelFormat)
{
    auto anwb = std::make_shared<ANativeWindowBuffer>();
    anwb->width = size.width.as_int();
    anwb->height = size.height.as_int();
    return std::make_shared<Picture>(anwb);
}

/* The rest of Mir, as far as it is not under test. */
static mg::BufferID next_id() { static std::atomic<int> n{0}; return mg::BufferID{++n}; }
mg::BufferBasic::BufferBasic() : buffer_id{next_id()} {}
mg::EGLSyncExtensions::EGLSyncExtensions() : eglCreateSyncKHR{}, eglDestroySyncKHR{}, eglClientWaitSyncKHR{} {}
mir::gl::Primitive mir::gl::tessellate_renderable_into_rectangle(mg::Renderable const&, geometry::Displacement const&) { return {}; }
void mir::gl::Texture::bind() const {}
mir::SharedLibrary::SharedLibrary(char const*) : so{nullptr} {}
mir::SharedLibrary::~SharedLibrary() noexcept {}
int mga::PropertiesOps::property_get(char const*, char*, char const*) const { return 0; }
mga::DeviceQuirks::DeviceQuirks(PropertiesWrapper const&, renderer::gl::Context const&) :
    num_framebuffers_{3}, gralloc_cannot_be_closed_safely_{}, enable_width_alignment_quirk{}, clear_fb_context_fence_{},
    fb_ion_heap_{}, working_egl_sync_{} {}
bool mga::DeviceQuirks::clear_fb_context_fence() const { return clear_fb_context_fence_; }
DeviceInfo::DeviceInfo(PrintMode) {}
std::string DeviceInfo::get(std::string, std::string fallback) { return fallback; }

void mir::log(logging::Severity, char const* component, char const* format, ...)
{
    static bool const loud = getenv("VERBOSE");
    if (!loud) return;
    char line[512];
    va_list args;
    va_start(args, format);
    vsnprintf(line, sizeof line, format, args);
    va_end(args);
    fprintf(stderr, "%s: %s\n", component, line);
}
