// Prints the ids of online displays that the capture helper created, one per line. The helper
// gives its display the serial number below, so a leftover one can be found after a failed run.
#include <CoreGraphics/CoreGraphics.h>
#include <stdio.h>

int main(void) {
    uint32_t count = 0;
    if (CGGetOnlineDisplayList(0, NULL, &count) != kCGErrorSuccess) return 1;
    CGDirectDisplayID ids[count ? count : 1];
    if (CGGetOnlineDisplayList(count, ids, &count) != kCGErrorSuccess) return 1;
    for (uint32_t index = 0; index < count; index++) {
        if (CGDisplaySerialNumber(ids[index]) == 0x464D0001) printf("%u\n", ids[index]);
    }
    return 0;
}
