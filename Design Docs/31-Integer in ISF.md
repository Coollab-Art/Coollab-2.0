*2026-03-13*

I wondered if the "long" type could also be used as a normal int type when we don't specify LABELS and VALUES.
**=>** Apparently not, the reference implementation always treats it as enum, and shows an empty dropdown if it doesn't have VALUES, even if it has MIN and MAX