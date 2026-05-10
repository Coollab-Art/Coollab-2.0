# Integer in ISF

*2026 March 13*

We considered using ISF's `long` type as a plain integer when LABELS/VALUES are absent. The reference implementation always treats it as an enum and shows an empty dropdown without VALUES - even when MIN/MAX are set - so we match that behavior.