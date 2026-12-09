#pragma once
#include <stddef.h>
#include "bearssl.h"

/* The root certificates trusted for HTTPS (trust_anchors.c, generated). */
extern const br_x509_trust_anchor TRUST_ANCHORS[];
extern const size_t TRUST_ANCHORS_NUM;
