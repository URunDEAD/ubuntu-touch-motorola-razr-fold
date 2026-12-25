/* Plugs a simulated monitor in and out of Mir's Android platform. Real: everything from mg::Display down to
 * RealHwc2Wrapper. Simulated: the composer, EGL, fences (fakes.cpp), and Mir's server around it (below).
 * Run by tests/run, see there. */
#include "fakes.h"
#include "display.h"
#include "display_buffer.h"
#include "display_component_factory.h"
#include "framebuffers.h"
#include "graphic_buffer_allocator.h"
#include "hwc_configuration.h"
#include "hwc_device.h"
#include "hwc_layers.h"
#include "hwc_report.h"
#include "native_window_report.h"
#include "real_hwc2_wrapper.h"
#include "mir/gl/program_factory.h"
#include "mir/graphics/display_report.h"
#include "mir/graphics/event_handler_register.h"
#include "mir/graphics/gl_config.h"
#include <condition_variable>
#include <cstdio>
#include <dirent.h>
#include <poll.h>
#include <random>
#include <thread>

namespace mg = mir::graphics;
namespace mga = mir::graphics::android;
using namespace std::chrono_literals;
using composer::cover;
using composer::inner;
using composer::monitor;

namespace
{
struct NoHwcReport : mga::HwcReport
{
    using Displays = std::array<hwc_display_contents_1_t*, HWC_NUM_DISPLAY_TYPES>;
    void report_list_submitted_to_prepare(Displays const&) const override {}
    void report_prepare_done(Displays const&) const override {}
    void report_set_list(Displays const&) const override {}
    void report_set_done(Displays const&) const override {}
    void report_overlay_optimization(mga::OverlayOptimization) const override {}
    void report_display_on() const override {}
    void report_display_off() const override {}
    void report_vsync_on() const override {}
    void report_vsync_off() const override {}
    void report_hwc_version(mga::HwcVersion) const override {}
    void report_legacy_fb_module() const override {}
    void report_power_mode(mga::PowerMode) const override {}
};
struct NoWindowReport : mga::NativeWindowReport
{
    void buffer_event(mga::BufferEvent, ANativeWindow const*, ANativeWindowBuffer*, int) const override {}
    void buffer_event(mga::BufferEvent, ANativeWindow const*, ANativeWindowBuffer*) const override {}
    void query_event(ANativeWindow const*, int, int) const override {}
    void perform_event(ANativeWindow const*, int, std::vector<int> const&) const override {}
};
struct NoDisplayReport : mg::DisplayReport
{
    void report_successful_setup_of_native_resources() override {}
    void report_successful_egl_make_current_on_construction() override {}
    void report_successful_egl_buffer_swap_on_construction() override {}
    void report_successful_display_construction() override {}
    void report_egl_configuration(EGLDisplay, EGLConfig) override {}
    void report_vsync(unsigned int, mg::Frame const&) override {}
    void report_successful_drm_mode_set_crtc_on_construction() override {}
    void report_drm_master_failure(int) override {}
    void report_vt_switch_away_failure() override {}
    void report_vt_switch_back_failure() override {}
};
struct PlainGL : mg::GLConfig, mir::gl::ProgramFactory
{
    struct Program : mir::gl::Program { operator GLuint() const override { return 1; } };
    struct Cache : mir::gl::TextureCache
    {
        std::shared_ptr<mir::gl::Texture> load(mg::Renderable const&) override { return {}; }
        void invalidate() override {}
        void drop_unused() override {}
    };
    int depth_buffer_bits() const override { return 0; }
    int stencil_buffer_bits() const override { return 0; }
    std::unique_ptr<mir::gl::Program> create_gl_program(std::string const&, std::string const&) const override
    { return std::make_unique<Program>(); }
    std::unique_ptr<mir::gl::TextureCache> create_texture_cache() const override { return std::make_unique<Cache>(); }
};
struct Factory : mga::DisplayComponentFactory
{
    std::shared_ptr<mga::RealHwc2Wrapper> const hwc = std::make_shared<mga::RealHwc2Wrapper>(std::make_shared<NoHwcReport>());
    std::unique_ptr<mga::FramebufferBundle> create_framebuffers(mg::DisplayConfigurationOutput const& c) override
    {
        /* Only alloc_framebuffer() is called, and the simulated one uses nothing of its object. */
        auto& allocator = *reinterpret_cast<mga::GraphicBufferAllocator*>(this);
        return std::make_unique<mga::Framebuffers>(allocator, c.modes[c.current_mode_index].size, c.current_format, 3);
    }
    std::unique_ptr<mga::DisplayDevice> create_display_device() override { return std::make_unique<mga::HwcDevice20>(hwc); }
    std::unique_ptr<mga::HwcConfiguration> create_hwc_configuration() override { return std::make_unique<mga::HwcPowerModeControl>(hwc); }
    std::unique_ptr<mga::LayerList> create_layer_list() override
    { return std::make_unique<mga::LayerList>(std::make_shared<mga::FloatSourceCrop>(), mg::RenderableList{}, mir::geometry::Displacement{0, 0}); }
    std::shared_ptr<mg::GraphicBufferAllocator> the_buffer_allocator() override { return {}; }
};

/* Mir's MultiThreadedCompositor, MediatingDisplayChanger and main loop, and the power switch of
 * lomiri-system-compositor, reduced to the calls that they make. */
struct Server : mg::EventHandlerRegister
{
    std::shared_ptr<PlainGL> const gl = std::make_shared<PlainGL>();
    mga::Display display{std::make_shared<Factory>(), gl, gl, std::make_shared<NoDisplayReport>(),
        std::make_shared<NoWindowReport>(), mga::OverlayOptimization::disabled};
    std::mutex changing;
    std::atomic<bool> composing{false};
    std::atomic<unsigned> composed{0};
    std::thread compositor;
    int changed{-1};
    mir::UniqueModulePtr<std::function<void(int)>> on_change;

    Server()
    {
        display.register_configuration_change_handler(*this, [this] { hardware_changed(); });
        start();
    }
    ~Server() { stop(); ++stopped; }
    static inline int stopped{0};

    void register_signal_handler(std::initializer_list<int>, std::function<void(int)> const&) override {}
    void register_signal_handler(std::initializer_list<int>, mir::UniqueModulePtr<std::function<void(int)>>) override {}
    void register_fd_handler(std::initializer_list<int>, void const*, std::function<void(int)> const&) override {}
    void register_fd_handler(std::initializer_list<int> fds, void const*, mir::UniqueModulePtr<std::function<void(int)>> f) override
    {
        changed = *fds.begin();
        on_change = std::move(f);
    }
    void unregister_fd_handler(void const*) override {}

    /* One turn of the main loop. An exception in here ends the display server. */
    bool turn(int timeout_ms)
    try
    {
        pollfd p{changed, POLLIN, 0};
        if (poll(&p, 1, timeout_ms) != 1) return false;
        (*on_change)(changed);
        return true;
    }
    catch (std::exception const& e) { fprintf(stderr, "%s\n", e.what()); fail("an exception left Mir's main loop"); }

    void start()
    {
        if (composing.exchange(true)) return;
        compositor = std::thread{[this]
        {
            try
            {
                display.for_each_display_sync_group([](mg::DisplaySyncGroup&) {});
                std::vector<mg::DisplayBuffer*> buffers;
                mg::DisplaySyncGroup* group;
                display.for_each_display_sync_group([&](mg::DisplaySyncGroup& g) { group = &g; });
                group->for_each_display_buffer([&](mg::DisplayBuffer& b) { buffers.push_back(&b); });
                while (composing)
                {
                    for (auto b : buffers)
                    {
                        auto target = dynamic_cast<mir::renderer::gl::RenderTarget*>(b->native_display_buffer());
                        target->make_current();
                        target->swap_buffers();
                        target->release_current();
                    }
                    group->post();
                    ++composed;
                    std::this_thread::sleep_for(100us);
                }
            }
            catch (std::exception const& e) { fprintf(stderr, "%s\n", e.what()); fail("an exception ended the compositor"); }
        }};
    }
    void stop()
    {
        if (composing.exchange(false)) compositor.join();
    }
    void apply(mg::DisplayConfiguration const& conf)
    {
        auto const before = display.configuration();
        try
        {
            if (display.apply_if_configuration_preserves_display_buffers(conf)) return;
            stop();
            display.configure(conf);
        }
        catch (std::exception const&)
        {
            stop();
            display.configure(*before);
        }
        start();
    }
    void hardware_changed()
    {
        auto const conf = display.configuration();
        std::lock_guard<std::mutex> lk(changing);
        try { apply(*conf); } catch (std::exception const&) { start(); }
    }
    void power(bool on, bool internal, bool external)
    {
        std::lock_guard<std::mutex> lk(changing);
        auto const conf = display.configuration();
        bool any = false;
        conf->for_each_output([&](mg::UserDisplayConfigurationOutput& o)
        {
            if (o.used && (o.type == mg::DisplayConfigurationOutputType::lvds ? internal : external))
                o.power_mode = on ? mir_power_mode_on : mir_power_mode_off;
            any |= o.used && o.power_mode == mir_power_mode_on;
        });
        stop();
        try { display.configure(*conf); } catch (std::exception const&) { return; }
        if (any) start();
    }
};

/* Each server may leave the fence of its last picture, and one layer. */
int open_files()
{
    int n = -Server::stopped;
    auto d = opendir("/proc/self/fd");
    while (readdir(d)) ++n;
    closedir(d);
    return n;
}
void settle(Server& s) { while (s.turn(50)) {} }
void frames(hwc2_display_t d, char const* what)
{
    auto& p = composer::port(d);
    int const before = p.frames;
    for (int i = 0; i < 400 && p.frames < before + 5; ++i) std::this_thread::sleep_for(5ms);
    if (p.frames < before + 5) fail(what);
}
void pull() { composer::port(monitor).there = false; }

void one_by_one()
{
    Server s;
    frames(inner, "the inner display is dark");
    composer::announce(monitor, false, false);
    composer::refresh(inner);
    settle(s);

    composer::plug(1920, 1080);
    composer::announce(monitor, true, false);
    settle(s);
    frames(monitor, "a monitor stays dark");
    frames(inner, "the inner display is dark beside a monitor");
    puts("plugged in: ok");

    composer::announce(cover, true, true);
    settle(s);
    frames(cover, "the cover display is dark after folding");
    frames(monitor, "a monitor goes dark on folding");
    composer::announce(inner, true, true);
    settle(s);
    frames(inner, "the inner display is dark after unfolding");

    /* Moved again while Mir works on the first change. */
    composer::announce(cover, true, true);
    auto const folded = s.display.configuration();
    composer::announce(inner, true, true);
    s.stop();
    s.display.configure(*folded);
    s.start();
    composer::announce(cover, true, true);
    settle(s);
    frames(cover, "the cover display is dark after the hinge moved to and fro");
    composer::announce(inner, true, true);
    settle(s);
    frames(inner, "the inner display is dark after the hinge moved to and fro");
    puts("folded and unfolded: ok");

    /* A composer that waits for a picture gets the last one again, on the panel in use only. */
    s.stop();
    int const drawn = composer::port(inner).frames;
    composer::announce(inner, true, true);
    if (composer::port(inner).frames != drawn + 1) fail("the last picture is not shown again");
    if (s.turn(50)) fail("showing a picture again bothers Mir");
    s.start();
    composer::announce(cover, true, true);
    settle(s);
    s.stop();
    int const covered = composer::port(cover).frames;
    composer::announce(cover, true, true);
    if (composer::port(cover).frames > covered + 1) fail("too many pictures again after folding");
    s.start();
    composer::announce(inner, true, true);
    settle(s);
    frames(inner, "the inner display is dark after the last picture was shown again");
    puts("last picture again: ok");

    s.power(false, true, true);
    if (composer::port(monitor).on) fail("a monitor stays on when the screen goes off");
    composer::announce(cover, true, true);
    settle(s);
    if (composer::port(monitor).on) fail("folding lights a monitor while the screen is off");
    composer::announce(inner, true, true);
    settle(s);
    s.power(true, true, true);
    frames(monitor, "a monitor stays dark after the screen was off");
    s.power(false, true, false);
    frames(monitor, "a monitor goes dark with the inner display");
    s.power(true, true, true);
    frames(inner, "the inner display stays dark");
    puts("screen off and on: ok");

    pull();
    std::this_thread::sleep_for(50ms);
    composer::announce(monitor, false, false);
    settle(s);
    frames(inner, "the inner display is dark after a monitor was pulled");
    puts("pulled: ok");

    /* The power switch reads the configuration and applies it a moment later. */
    auto const without = s.display.configuration();
    composer::plug(1920, 1080);
    composer::announce(monitor, true, false);
    settle(s);
    auto const with = s.display.configuration();
    s.apply(*without);
    frames(monitor, "a monitor goes dark when the power switch did not know it yet");
    pull();
    composer::announce(monitor, false, false);
    settle(s);
    s.stop();
    s.display.configure(*with);
    s.start();
    frames(inner, "the inner display is dark when the power switch still knew a pulled monitor");
    puts("came and went beside the power switch: ok");

    composer::plug(1920, 1080);
    composer::announce(monitor, true, false);
    settle(s);
    s.power(false, true, true);
    pull();
    composer::announce(monitor, false, false);
    settle(s);
    s.power(true, true, true);
    frames(inner, "the inner display stays dark after a monitor was pulled with the screen off");
    puts("pulled while the screen is off: ok");

    composer::plug(1920, 1080);
    composer::announce(monitor, true, false);
    pull();
    settle(s);
    frames(inner, "the inner display is dark after a short contact");
    composer::announce(monitor, false, false);
    settle(s);
    puts("pulled before Mir looked: ok");

    composer::plug(3840, 2160);
    composer::announce(monitor, true, false);
    settle(s);
    frames(monitor, "the second monitor stays dark");
    composer::announce(monitor, false, false);
    composer::plug(3840, 2160);
    composer::announce(monitor, true, false);
    settle(s);
    frames(monitor, "a monitor stays dark after a loose contact");
    composer::announce(monitor, true, false);
    settle(s);
    frames(monitor, "a monitor goes dark when it is announced twice");
    composer::announce(monitor, false, false);
    composer::announce(monitor, false, false);
    composer::refresh(inner);
    settle(s);
    frames(inner, "the inner display is dark after a loose contact");
    puts("loose contact: ok");
}

/* Everything at once. Each worker counts its turns, and one that stops turning is a deadlock. */
void at_once(int seconds, unsigned seed)
{
    Server s;
    std::atomic<bool> done{false};
    struct Worker { char const* name; std::atomic<unsigned> turns{0}; std::thread thread; };
    Worker workers[7];
    int n = 0;
    auto const work = [&](char const* name, auto turn)
    {
        auto& w = workers[n];
        w.name = name;
        w.thread = std::thread{[&w, &done, turn, seed = seed + n++]() mutable
        {
            std::minstd_rand random{seed + 1};
            while (!done)
            {
                turn([&](int below) { return int(random() % below); });
                ++w.turns;
            }
        }};
    };
    auto const nap = [](int us) { std::this_thread::sleep_for(std::chrono::microseconds{us}); };
    work("main loop", [&](auto) { s.turn(10); });
    work("monitor", [&](auto random)
    {
        random(2) ? composer::plug(1920, 1080) : composer::plug(3840, 2160);
        composer::announce(monitor, true, false);
        nap(random(random(4) ? 20000 : 500));
        if (random(4)) pull();
        nap(random(2000));
        composer::announce(monitor, false, false);
        pull();
        nap(random(5000));
    });
    work("hinge", [&, closed = false](auto random) mutable
    {
        if (random(3)) closed = !closed; /* or the same panel again, for its last picture */
        composer::announce(closed ? cover : inner, true, true);
        nap(random(20000));
    });
    work("power", [&](auto random) { int const which = 1 + random(3); s.power(random(3), which & 1, which & 2); nap(random(20000)); });
    work("vsync", [&](auto random) { composer::vsync(random(2) ? inner : monitor); nap(200); });
    work("refresh", [&](auto random) { composer::refresh(random(2) ? inner : monitor); nap(500); });
    work("client", [&](auto random)
    {
        s.display.last_frame_on(1 + random(2));
        try { s.display.configuration(); } catch (std::exception const& e) { fprintf(stderr, "%s\n", e.what()); fail("configuration() failed"); }
        nap(random(3000));
    });
    for (int i = 0; i < seconds; i += 5)
    {
        unsigned before[7];
        for (int w = 0; w < n; ++w) before[w] = workers[w].turns;
        std::this_thread::sleep_for(5s);
        for (int w = 0; w < n; ++w)
            if (workers[w].turns == before[w])
            {
                fprintf(stderr, "%s hangs\n", workers[w].name);
                fail("deadlock");
            }
    }
    done = true;
    for (int w = 0; w < n; ++w)
    {
        workers[w].thread.join();
        printf("  %s: %u\n", workers[w].name, workers[w].turns.load());
    }
    settle(s);
    s.power(true, true, true);
    composer::plug(1920, 1080);
    composer::announce(inner, true, true);
    composer::announce(monitor, true, false);
    settle(s);
    frames(inner, "the inner display is dark in the end");
    frames(monitor, "a monitor stays dark in the end");
    composer::announce(monitor, false, false);
    settle(s);
    printf("  pictures: %u\n", s.composed.load());
}
}

int main(int argc, char** argv)
{
    int const seconds = argc > 1 ? atoi(argv[1]) : 10;
    unsigned const seed = argc > 2 ? atoi(argv[2]) : 1;
    setvbuf(stdout, nullptr, _IOLBF, 0);
    for (auto d : {inner, cover})
    {
        auto& p = composer::port(d);
        p.width = d == inner ? 2484 : 1080;
        p.height = d == inner ? 2232 : 2520;
        p.there = true;
    }
    auto const files = open_files();
    one_by_one();
    if (open_files() > files) fail("files stay open after one monitor");
    at_once(seconds, seed);
    if (open_files() > files) fail("files stay open");
    puts("all at once: ok");
    composer::calls_back = true;
    at_once(seconds, seed);
    if (open_files() > files) fail("files stay open");
    if (composer::layers > Server::stopped) fail("layers are never destroyed");
    puts("all at once, called back from inside the composer: ok");
}
