// Declarations for the C that runtime modules embed.
static void ink_hook(int slot, double value, int type);
static jsval ink_error_text(void);
static int ink_path(uint32_t points, uint32_t count);
static int ink_commit(uint32_t text, int type);
static int ink_post(uint32_t text, int type);
static int ink_post_bytes(uint32_t text, int type, uint32_t bytes, uint32_t length);
static int ink_next_id(double* id);
static void ink_schedule(double id, double delay);
static void ink_cancel(double id);
static double ink_now(void);
static jsval ink_url(uint32_t operation, uint32_t text, int type, uint32_t base, int base_type);
static int ink_packed(uint32_t array, uint32_t from, uint32_t count);
static uint32_t ink_utf8_length(uint32_t text, int type);
static void ink_utf8_write(uint32_t text, int type, uint32_t bytes);
static jsval ink_utf8_decode(uint32_t bytes, uint32_t length, int fatal, int stream, uint32_t* consumed);
static int ink_locale_compare(uint32_t a, int a_type, uint32_t b, int b_type);
static jsval ink_normalize(uint32_t text, int type, int form);
