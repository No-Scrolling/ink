// Declarations for the C that runtime modules embed.
static void ink_hook(int slot, double value, int type);
static jsval ink_error_text(void);
static int ink_path(uint32_t points, uint32_t count);
static int ink_commit(size_t from);
static int ink_post(size_t from);
static int ink_post_bytes(size_t from, uint32_t bytes, uint32_t length);
// The messages being written, and how far the one being delivered has been read.
static size_t ink_out_length;
static void ink_out_byte(uint8_t byte);
static void ink_out_number(double value);
static void ink_out_string(uint32_t text, int type);
static void ink_out_key(uint32_t text, int type);
static uint8_t ink_in_byte(void);
static double ink_in_varint(void);
static double ink_in_float(void);
static jsval ink_in_text(size_t length);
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
