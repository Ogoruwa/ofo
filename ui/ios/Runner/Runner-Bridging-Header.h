#import "GeneratedPluginRegistrant.h"

#include <stddef.h>
#include <stdint.h>

typedef uint8_t (*OfoEnvelopeCallbackFn)(
    void *user_data,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len
);

void ofo_trigger_local_halt(void);
uint8_t ofo_register_secret_envelope(
    void *user_data,
    OfoEnvelopeCallbackFn wrap_fn,
    OfoEnvelopeCallbackFn unwrap_fn
);
