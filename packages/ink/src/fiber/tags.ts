// A leaf: modules read these as they load, and imports of the host tree reach back to them.
export const ROOT = 0, HOST = 1, TEXT = 2, FUNCTION = 3, FRAGMENT = 4, SPECIAL = 5, PORTAL = 6;
