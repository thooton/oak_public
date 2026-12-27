/* oak-core for programs in other languages: link liboak_core_ffi.a
 * (cargo build --release -p oak-core-ffi).
 *
 * Text and bytes go in as a pointer and a length (a length of 0 may come with
 * any pointer). What comes back is an OakBuf, never NULL: read it with
 * oakcore_status, oakcore_len and oakcore_copy, then free it with
 * oakcore_free. A Rust panic is an OakBuf with the status OAKCORE_PANIC.
 * Every function may be called from any thread. */
#ifndef OAK_CORE_H
#define OAK_CORE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct OakBuf OakBuf;

#define OAKCORE_OK 0
#define OAKCORE_FAILED (-1) /* the bytes are the message */
#define OAKCORE_PANIC (-2)
#define OAKCORE_REJECTED 1 /* oakcore_renew */

int32_t oakcore_status(const OakBuf *b);
size_t oakcore_len(const OakBuf *b);
/* Copies at most cap bytes to out; returns how many. */
size_t oakcore_copy(const OakBuf *b, uint8_t *out, size_t cap);
void oakcore_free(OakBuf *b);

/* Whether a shell command sleeps too long: OAKCORE_FAILED with the message
 * for the model, which goes on with advice after "use an until-loop (e.g.
 * `...`". */
OakBuf *oakcore_sleep_check(const uint8_t *command, size_t command_len, const uint8_t *advice, size_t advice_len);

/* The SHA-256 of data in hex (a key is named by its first 12 digits). */
OakBuf *oakcore_sha256_hex(const uint8_t *data, size_t len);
/* 32 random bytes in URL-safe base64, and a random UUID. */
OakBuf *oakcore_random_string(void);
OakBuf *oakcore_new_uuid(void);

/* Replaces a file whole or not at all, readable by its owner only. */
OakBuf *oakcore_write_private(const uint8_t *path, size_t path_len, const uint8_t *data, size_t data_len);

/* Trades a login's refresh token for new tokens at its login server, waited
 * for (30 s at most). login is JSON: {"service": "claude", "codex",
 * "antigravity" or "quick", "refresh_token", and for Quick "client_id",
 * "client_secret", "oidc_region", "token_endpoint", "resource"}; "url" asks
 * another server than the service's. Gives {"access_token", "refresh_token"
 * and "id_token" ("" when there is none: the old refresh token goes on),
 * "expires_at" (ms since 1970)}, OAKCORE_REJECTED when the server turned the
 * login down for good, or OAKCORE_FAILED. */
OakBuf *oakcore_renew(const uint8_t *login, size_t len);

/* Who an account is: from a Claude OAuth profile (JSON), as {"id","name",
 * "email","plan"}; from a Codex login's tokens, as {"account_id","email",
 * "plan","exp"} (exp, in seconds since 1970, may be null). */
OakBuf *oakcore_claude_profile(const uint8_t *json, size_t len);
OakBuf *oakcore_codex_identity(const uint8_t *access, size_t access_len, const uint8_t *id_token, size_t id_token_len);

/* An HTTP request over TLS, waited for. headers is "Name: value" lines. The
 * status is the reply's (its body the bytes, cut at limit), or
 * OAKCORE_FAILED with why there is none. */
OakBuf *oakcore_fetch(const uint8_t *method, size_t method_len, const uint8_t *url, size_t url_len,
                      const uint8_t *headers, size_t headers_len, const uint8_t *body, size_t body_len,
                      size_t limit, uint64_t timeout_ms);

#ifdef __cplusplus
}
#endif

#endif
