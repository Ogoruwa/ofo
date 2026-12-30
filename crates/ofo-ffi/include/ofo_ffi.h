#ifndef OFO_FFI_H
#define OFO_FFI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Local Tier 9 Halt (requires neither local unlock nor OTP). */
void ofo_trigger_local_halt(void);

/* Complete an OS-unwrapped one-time local unlock challenge (UTF-8 hex bytes). Returns 1 on success. */
uint8_t ofo_complete_local_unlock(const uint8_t *token_ptr, size_t token_len);

/* Inject an iOS NWBrowser-discovered _ofo._tcp endpoint ("IP:PORT") into WarmDiscoveryCache. */
uint8_t ofo_inject_discovered_endpoint(
    const uint8_t *addr_ptr, size_t addr_len,
    const uint8_t *label_ptr, size_t label_len,
    uint8_t pairing_open);

#ifdef __cplusplus
}
#endif

#endif /* OFO_FFI_H */
