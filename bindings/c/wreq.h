/* C ABI for wreq (bindings/c). All strings are NUL-terminated UTF-8 JSON. */
#ifndef WREQ_H
#define WREQ_H

#ifdef __cplusplus
extern "C" {
#endif

typedef struct WreqClient WreqClient;

/* Options, all optional: {"profile": "chrome_157", "platform": "windows", "timeout_ms": 30000,
   "redirects": true}. Profile and platform names are wreq-util's serde names. The client keeps no cookies:
   send them as headers. Set retries=false to disable automatic replays and max_response_bytes
   to a positive byte limit (enforced while streaming). Omit these to retain defaults.
   Returns NULL when the options are invalid. */
WreqClient *wreq_client_new(const char *options);

/* Request: {"method": "GET", "url": "https://...", "headers": [["name", "value"], ...], "body": "<base64>"}.
   Returns {"status": 200, "url": "...", "headers": [["name", "value"], ...], "body": "<base64>"} or
   {"error": "message"}; free it with wreq_string_free. Requests on one client run one at a time. */
char *wreq_client_request(WreqClient *client, const char *request);

void wreq_string_free(char *value);
void wreq_client_free(WreqClient *client);

#ifdef __cplusplus
}
#endif

#endif
