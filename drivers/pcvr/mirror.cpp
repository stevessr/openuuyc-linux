// Official OpenVR background mirror reader. No scene takeover, injection or game launch.
#define GL_GLEXT_PROTOTYPES
#include <SDL.h>
#include <SDL_opengl.h>
#include "vendor/openvr.h"
#include "mirror_pose.h"
#include <dlfcn.h>
#include <cstdio>
#include <cstring>
#include <cstdlib>
#include <csignal>
#include <chrono>
#include <stdexcept>
#include <vector>
#include <string>
#include "mirror_extent.h"
static volatile std::sig_atomic_t stopped=0;
static void stop(int) {stopped=1;}
static void require(bool value,const char *message) {if(!value) throw std::runtime_error(message);}
struct Client {
    void *library=nullptr;
    void (*shutdown)()=nullptr;
    bool initialized=false;
    vr::IVRSystem *system=nullptr;vr::IVRCompositor *compositor=nullptr;
    explicit Client(const char *path) {
        require(path && path[0]=='/',"OpenVR library path must be absolute");
        // This process explicitly targets SteamVR, never an inherited xrizer
        // override. Changes are local to this short-lived helper process.
        unsetenv("VR_OVERRIDE");unsetenv("XR_RUNTIME_JSON");
        library=dlopen(path,RTLD_NOW|RTLD_LOCAL);require(library,"cannot load installed OpenVR library");
    }
    vr::EVRInitError connect() {
        auto init=reinterpret_cast<uint32_t(*)(vr::EVRInitError*,vr::EVRApplicationType,const char*)>(dlsym(library,"VR_InitInternal2"));
        auto get=reinterpret_cast<void*(*)(const char*,vr::EVRInitError*)>(dlsym(library,"VR_GetGenericInterface"));
        shutdown=reinterpret_cast<void(*)()>(dlsym(library,"VR_ShutdownInternal"));
        require(init && get && shutdown,"installed OpenVR exports are incomplete");
        vr::EVRInitError error=vr::VRInitError_None;
        // The SDK explicitly defines Background as not starting SteamVR.
        init(&error,vr::VRApplication_Background,nullptr);if(error!=vr::VRInitError_None) return error;
        initialized=true;
        system=static_cast<vr::IVRSystem*>(get(vr::IVRSystem_Version,&error));
        if(error!=vr::VRInitError_None || !system) return error==vr::VRInitError_None?vr::VRInitError_Init_InterfaceNotFound:error;
        compositor=static_cast<vr::IVRCompositor*>(get(vr::IVRCompositor_Version,&error));
        return compositor?error:vr::VRInitError_Init_InterfaceNotFound;
    }
    ~Client() {if(initialized && shutdown) shutdown();if(library) dlclose(library);}
};
struct GL {
    SDL_Window *window=nullptr;SDL_GLContext context=nullptr;
    GL() {
        require(SDL_Init(SDL_INIT_VIDEO)==0,"SDL video unavailable");
        SDL_GL_SetAttribute(SDL_GL_CONTEXT_MAJOR_VERSION,3);SDL_GL_SetAttribute(SDL_GL_CONTEXT_MINOR_VERSION,3);
        window=SDL_CreateWindow("OpenUUYC SteamVR mirror",0,0,32,32,SDL_WINDOW_OPENGL|SDL_WINDOW_HIDDEN);
        require(window,"hidden OpenGL window unavailable");context=SDL_GL_CreateContext(window);
        require(context,"OpenGL context unavailable");
    }
    ~GL(){if(context) SDL_GL_DeleteContext(context);if(window) SDL_DestroyWindow(window);SDL_Quit();}
};
struct Mirror {
    vr::IVRCompositor *compositor;vr::glUInt_t texture=0;vr::glSharedTextureHandle_t shared=nullptr;
    Mirror(vr::IVRCompositor *c,vr::EVREye eye):compositor(c) {
        auto error=c->GetMirrorTextureGL(eye,&texture,&shared);
        if(error!=vr::VRCompositorError_None || !texture || !shared) {
            if(texture && shared) {c->ReleaseSharedGLTexture(texture,shared);texture=0;shared=nullptr;}
            throw std::runtime_error("SteamVR GL mirror texture unavailable");
        }
    }
    ~Mirror(){if(texture && shared) compositor->ReleaseSharedGLTexture(texture,shared);}
};
struct Access {
    Mirror &mirror;
    explicit Access(Mirror &m):mirror(m){mirror.compositor->LockGLSharedTextureForAccess(mirror.shared);}
    ~Access(){mirror.compositor->UnlockGLSharedTextureForAccess(mirror.shared);}
};
struct Readback {
    GLuint source=0,target=0,texture=0,pbo=0;
    uint32_t texture_width=0,texture_height=0;
    size_t pbo_bytes=0;
    bool unsupported_extent=false;
    bool use_pbo=true;
    Readback(){
        glGenFramebuffers(1,&source);
        glGenFramebuffers(1,&target);
        glGenTextures(1,&texture);
        glGenBuffers(1,&pbo);
    }
    ~Readback(){
        if(pbo) glDeleteBuffers(1,&pbo);
        glDeleteTextures(1,&texture);
        glDeleteFramebuffers(1,&source);
        glDeleteFramebuffers(1,&target);
    }
    bool read(Mirror &mirror,uint32_t &width,uint32_t &height,std::vector<unsigned char> &rgba) {
        unsupported_extent=false;
        Access access(mirror);
        glBindTexture(GL_TEXTURE_2D,mirror.texture);
        GLint w=0,h=0;glGetTexLevelParameteriv(GL_TEXTURE_2D,0,GL_TEXTURE_WIDTH,&w);glGetTexLevelParameteriv(GL_TEXTURE_2D,0,GL_TEXTURE_HEIGHT,&h);
        if(!mirror_native_extent(w,h,width,height)) {unsupported_extent=true;return false;}
        glBindTexture(GL_TEXTURE_2D,texture);
        if(texture_width!=width || texture_height!=height) {
            glTexImage2D(GL_TEXTURE_2D,0,GL_RGBA8,width,height,0,GL_RGBA,GL_UNSIGNED_BYTE,nullptr);
            if(glGetError()!=GL_NO_ERROR) return false;
            texture_width=width;texture_height=height;
        }
        glBindFramebuffer(GL_READ_FRAMEBUFFER,source);glFramebufferTexture2D(GL_READ_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,GL_TEXTURE_2D,mirror.texture,0);
        glBindFramebuffer(GL_DRAW_FRAMEBUFFER,target);glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,GL_TEXTURE_2D,texture,0);
        if(glCheckFramebufferStatus(GL_READ_FRAMEBUFFER)!=GL_FRAMEBUFFER_COMPLETE || glCheckFramebufferStatus(GL_DRAW_FRAMEBUFFER)!=GL_FRAMEBUFFER_COMPLETE) return false;
        glBlitFramebuffer(0,h,w,0,0,0,width,height,GL_COLOR_BUFFER_BIT,GL_NEAREST);
        glBindFramebuffer(GL_READ_FRAMEBUFFER,target);glReadBuffer(GL_COLOR_ATTACHMENT0);
        const size_t needed=size_t(width)*height*4;
        if(rgba.size()!=needed) rgba.resize(needed);
        if(use_pbo && pbo) {
            glBindBuffer(GL_PIXEL_PACK_BUFFER,pbo);
            if(pbo_bytes!=needed) {
                glBufferData(GL_PIXEL_PACK_BUFFER,GLsizeiptr(needed),nullptr,GL_STREAM_READ);
                if(glGetError()==GL_NO_ERROR) pbo_bytes=needed;
                else {
                    glBindBuffer(GL_PIXEL_PACK_BUFFER,0);
                    use_pbo=false;
                }
            }
        }
        if(use_pbo && pbo && pbo_bytes==needed) {
            glReadPixels(0,0,width,height,GL_RGBA,GL_UNSIGNED_BYTE,nullptr);
            void *mapped=glMapBufferRange(GL_PIXEL_PACK_BUFFER,0,GLsizeiptr(needed),GL_MAP_READ_BIT);
            if(mapped) {
                std::memcpy(rgba.data(),mapped,needed);
                glUnmapBuffer(GL_PIXEL_PACK_BUFFER);
                glBindBuffer(GL_PIXEL_PACK_BUFFER,0);
                return glGetError()==GL_NO_ERROR;
            }
            glBindBuffer(GL_PIXEL_PACK_BUFFER,0);
            use_pbo=false;
        }
        glReadPixels(0,0,width,height,GL_RGBA,GL_UNSIGNED_BYTE,rgba.data());
        return glGetError()==GL_NO_ERROR;
    }
};
static bool detect_own_hmd(vr::IVRSystem *system) {
    if(!system) return false;
    char buffer[128]{};
    vr::ETrackedPropertyError err=vr::TrackedProp_Success;
    uint32_t len=system->GetStringTrackedDeviceProperty(
        vr::k_unTrackedDeviceIndex_Hmd,vr::Prop_TrackingSystemName_String,
        buffer,sizeof(buffer),&err);
    return err==vr::TrackedProp_Success && len>0 && !std::strcmp(buffer,"openuuyc");
}
int main(int argc,char **argv) {
    try {
        const char *library=nullptr;bool probe=false;bool follow_scene=false;
        for(int i=1;i<argc;i++) {
            if(!std::strcmp(argv[i],"--library") && i+1<argc) library=argv[++i];
            else if(!std::strcmp(argv[i],"--probe")) probe=true;
            else if(!std::strcmp(argv[i],"--follow-scene")) follow_scene=true;
            else throw std::runtime_error("usage: --library ABSOLUTE_OPENVR_API [--probe] [--follow-scene]");
        }
        Client client(library);auto error=client.connect();
        if(error!=vr::VRInitError_None) {
            std::printf("{\"available\":false,\"openvr_error\":%d,\"own_hmd\":false,\"reason\":\"existing SteamVR runtime unavailable\"}\n",int(error));
            return probe?0:3;
        }
        bool own_hmd=detect_own_hmd(client.system);
        uint32_t scene=client.compositor->GetCurrentSceneFocusProcess();
        std::printf("{\"available\":%s,\"scene_pid\":%u,\"renderer_pid\":%u,\"own_hmd\":%s,\"mode\":\"%s\"}\n",
            (scene || follow_scene)?"true":"false",scene,client.compositor->GetLastFrameRenderer(),
            own_hmd?"true":"false",follow_scene?"follow-scene":"background-mirror-observer");std::fflush(stdout);
        if(probe) return 0;
        require(scene || follow_scene,"no running VR scene to attach");
        require(std::getenv("OPENUUYC_STEREO_CAPTURE"),"host stereo export must be explicitly supplied");
        GL gl;Mirror left(client.compositor,vr::Eye_Left),right(client.compositor,vr::Eye_Right);Readback readback;
        // Announce a usable attach only after both GL mirror textures exist, so
        // the host never reports a live stream that could not read an eye.
        std::printf("{\"attached\":true,\"scene_pid\":%u,\"renderer_pid\":%u,\"own_hmd\":%s}\n",
            scene,client.compositor->GetLastFrameRenderer(),own_hmd?"true":"false");std::fflush(stdout);
        std::vector<unsigned char> eyes[2];uint32_t width[2],height[2];uint32_t previous=0;
        std::signal(SIGINT,stop);std::signal(SIGTERM,stop);
        // Own virtual HMD already renders in OpenUUYC LOCAL space (origin 0);
        // external physical HMDs require host rigid alignment (origin 1).
        oust_set_origin(own_hmd?0:1);
        // A stalled attach must say why: the host mirrors these lines into its
        // status so the headset shows a reason instead of waiting in silence.
        auto began=std::chrono::steady_clock::now();
        const char *waiting=nullptr;auto announced=began;
        auto notice=[&](const char *reason) {
            auto now=std::chrono::steady_clock::now();
            if(waiting && !std::strcmp(waiting,reason) && now-announced<std::chrono::seconds(5)) return;
            waiting=reason;announced=now;
            auto seconds=std::chrono::duration_cast<std::chrono::seconds>(now-began).count();
            std::printf("{\"wait\":\"%s\",\"seconds\":%lld}\n",reason,(long long)seconds);std::fflush(stdout);
        };
        while(!stopped) {
            uint32_t current_scene=client.compositor->GetCurrentSceneFocusProcess();
            if(follow_scene) {
                if(current_scene!=scene) {scene=current_scene;previous=0;}
            } else {
                require(current_scene==scene,"scene changed; explicit reattachment required");
            }
            uint32_t renderer=client.compositor->GetLastFrameRenderer();
            vr::Compositor_FrameTiming before{};before.m_nSize=sizeof(before);
            // Wait for a newly presented frame instead of re-reading the same
            // one on a fixed delay: the compositor's own cadence paces us.
            const char *reason=nullptr;
            if(!client.compositor->GetFrameTiming(&before)) reason="frame-timing-unavailable";
            else if(before.m_nFrameIndex==previous) reason="waiting-new-frame";
            else if(!own_hmd && (!before.m_HmdPose.bPoseIsValid || !before.m_HmdPose.bDeviceIsConnected)) reason="headset-pose-invalid";
            else if(follow_scene ? (scene!=0 && renderer!=0 && renderer!=scene) : (renderer!=scene)) reason="scene-renderer-not-focused";
            if(reason) {notice(reason);SDL_Delay(2);continue;}
            if(!readback.read(left,width[0],height[0],eyes[0]) || !readback.read(right,width[1],height[1],eyes[1]))
                throw std::runtime_error(readback.unsupported_extent
                    ? "native mirror extent unsupported (each eye must be even and within 64..4096)"
                    : "SteamVR mirror GPU readback failed");
            vr::Compositor_FrameTiming after{};after.m_nSize=sizeof(after);
            uint32_t after_scene=client.compositor->GetCurrentSceneFocusProcess();
            uint32_t after_renderer=client.compositor->GetLastFrameRenderer();
            bool scene_mismatch=follow_scene
                ? (after_scene!=scene || (scene!=0 && after_renderer!=0 && after_renderer!=scene))
                : (after_scene!=scene || after_renderer!=scene);
            if(!client.compositor->GetFrameTiming(&after) || after.m_nFrameIndex!=before.m_nFrameIndex ||
               scene_mismatch || width[0]!=width[1] || height[0]!=height[1]) continue;
            float views[22],head[7];
            bool valid=own_hmd ? true : mirror_head(before.m_HmdPose.mDeviceToAbsoluteTracking,head);
            for(int eye=0;eye<2;eye++) {
                float l,r,down,up;client.system->GetProjectionRaw(vr::EVREye(eye),&l,&r,&down,&up);
                auto pose=mirror_product(before.m_HmdPose.mDeviceToAbsoluteTracking,client.system->GetEyeToHeadTransform(vr::EVREye(eye)));
                valid &= mirror_view(pose,l,r,down,up,views+eye*11);
            }
            // The host gates frame freshness on this machine's CLOCK_MONOTONIC
            // (steady_clock here); SteamVR's own system clock epoch is not
            // guaranteed to match it.
            if(!valid) continue;
            uint64_t ns=uint64_t(std::chrono::duration_cast<std::chrono::nanoseconds>(
                std::chrono::steady_clock::now().time_since_epoch()).count());
            oust_set_views(views);
            if(!own_hmd) oust_set_head(head);
            for(uint32_t eye=0;eye<2;eye++) oust_capture_eye(eye,uint64_t(before.m_nFrameIndex)+1,ns,width[eye],height[eye],width[eye]*4,eyes[eye].data());
            previous=before.m_nFrameIndex;
        }
        return 0;
    } catch(const std::exception &error) {std::fprintf(stderr,"SteamVR mirror: %s\n",error.what());return 2;}
}
