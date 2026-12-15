#ifndef ALERT_BACKEND_ABI_H
#define ALERT_BACKEND_ABI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define ALERT_BACKEND_ABI_VERSION 1u

/* Status codes returned by IAlertPlayerBackend functions */
#define ALERT_OK                    0
#define ALERT_ERR_INVALID_ARG      -1
#define ALERT_ERR_INIT_FAILED      -2
#define ALERT_ERR_NOT_READY        -3
#define ALERT_ERR_MEDIA_LOAD       -4
#define ALERT_ERR_UNSUPPORTED      -5
#define ALERT_ERR_RUNTIME_MISSING  -6

/* Capability bitflags */
#define ALERT_CAP_D3D11_SHARED_TEXTURE  (1u << 0)
#define ALERT_CAP_PREMULTIPLIED_ALPHA   (1u << 1)
#define ALERT_CAP_HW_DECODE_D3D11VA     (1u << 2)
#define ALERT_CAP_PCM_AUDIO_PULL        (1u << 3)
#define ALERT_CAP_INTERNAL_AUDIO_OUT    (1u << 4)
#define ALERT_CAP_NATIVE_TEXT_OVERLAY   (1u << 5)
#define ALERT_CAP_CPU_FALLBACK          (1u << 6)
#define ALERT_CAP_WEB_URL_NATIVE        (1u << 7)

typedef struct AlertBackendCapabilities {
    char id[64];
    char display_name[128];
    char version[32];
    char supported_codecs[256];
    uint32_t flags;
    bool hw_accel_active;
    bool runtime_available;
    uint8_t _reserved[2];
    char status_message[256];
} AlertBackendCapabilities;

typedef struct AlertBackendVTable {
    uint32_t abi_version;
    uint32_t struct_size;
    void *instance;

    int32_t (*init)(void *inst, void *d3d11_device_ptr, uint32_t width, uint32_t height, uint32_t target_fps);
    int32_t (*play)(void *inst, const char *media_path_utf8, const char *overlay_json_utf8, bool loop_playback);
    int32_t (*stop)(void *inst);
    int32_t (*clear)(void *inst);
    int32_t (*set_volume)(void *inst, float volume);
    int32_t (*tick)(void *inst, uint64_t delta_ns);
    uint64_t (*get_shared_texture_handle)(void *inst);
    int32_t (*get_frame_rgba_fallback)(
        void *inst,
        const uint8_t **out_ptr,
        uint32_t *out_width,
        uint32_t *out_height,
        uint32_t *out_stride
    );
    uint32_t (*pull_audio_pcm)(
        void *inst,
        float *out_interleaved_f32,
        uint32_t max_frames,
        uint32_t *out_sample_rate,
        uint32_t *out_channels
    );
    int32_t (*get_capabilities)(void *inst, AlertBackendCapabilities *out_caps);
    bool (*is_playing)(void *inst);
    void (*destroy)(void *inst);
} AlertBackendVTable;

#ifdef _WIN32
#define ALERT_BACKEND_EXPORT __declspec(dllexport)
#else
#define ALERT_BACKEND_EXPORT
#endif

/* Required DLL entry points */
ALERT_BACKEND_EXPORT AlertBackendVTable *create_alert_backend(void);
ALERT_BACKEND_EXPORT void destroy_alert_backend_vtable(AlertBackendVTable *vtable);

#ifdef __cplusplus
}
#endif

#endif /* ALERT_BACKEND_ABI_H */
