#ifndef SLS_MOBILE_H
#define SLS_MOBILE_H

#include <stdint.h>

typedef void (*sls_ios_orientation_fn)(int32_t is_landscape);

void sls_register_ios_orientation_callback(sls_ios_orientation_fn cb);
void sls_ios_main(void);

#endif // SLS_MOBILE_H
