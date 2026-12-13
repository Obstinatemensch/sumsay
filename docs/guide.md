# SumSay

SumSay is a local-first, deterministic text calculator runtime for MCP clients.

It consists of a pure calculator engine, a single local SQLite/WAL state store,
and two local MCP provider modes: managed stdio for an owning local Agent
Runtime, plus an explicit developer loopback tester. See each crate's
documentation for its public API and runtime configuration.

## Development

```powershell
cargo test --workspace
cargo run -p sumsay-runtime -- serve-dev
```

The developer loopback mode creates its local state directory and a bearer
token on first run. Managed stdio mode never creates that token. SumSay is
intentionally single-host and does not support a network filesystem or a
multi-node deployment.

## Developer loopback mode

Build and start the developer-only loopback MCP tester:

```powershell
cargo run --release -p sumsay-runtime -- serve-dev
```

It listens on `http://127.0.0.1:4317/mcp` by default. The generated
`runtime.token` in the local SumSay state directory is required as a bearer
token for MCP clients. The supported stateless MCP methods are
`server/discover`, `tools/list`, and `tools/call`; the calculator, session, and
notebook operations are exposed as MCP tools.

For an easier calculator test loop, open `http://127.0.0.1:4317/ui` while the
runtime is running. The bundled local page has one source field, evaluates
through the same MCP endpoint, and offers a collapsed local Guide. It uses a
short-lived browser session and never displays or stores the bearer token.

`serve` remains a compatibility alias for `serve-dev`; it is not the managed
production-provider command.

## Managed local-provider mode

An owning Local Agent Runtime launches SumSay as a child process with private
stdin/stdout pipes:

```powershell
sumsay-runtime managed-stdio
```

This mode opens no TCP listener, creates no `runtime.token`, and exposes no
`/ui` or `/mcp/ui-session` surface. Its first inherited stdin line must be the
private bootstrap record containing a canonical, unpadded base64url 32-byte
secret. The child consumes it once and emits no bootstrap response. Every later
newline-delimited JSON-RPC request must include a short-lived HMAC invocation
proof under `_meta["com.sumsay.local/invocationProof"]`. The proof binds the
local user, device, agent instance, task, capability, tool-call ID, nonce,
method, tool name, canonical argument hash, and expiry. Replayed, expired, or
modified calls are rejected before the calculator/state executor runs.

The future Local Agent Runtime owns proof creation, task capabilities, user
approval, and cloud communication. SumSay only verifies its local managed
transport proof; it never accepts cloud credentials or a cloud-originated MCP
endpoint.

Managed `session.open` creates a durable, non-secret owner record containing
the local user, device, agent instance, and task. Every later managed session
or notebook operation requires the exact same tuple, including after a restart.
Managed mode never adopts an older developer/legacy session that lacks this
owner record; the explicit developer loopback mode retains its legacy behavior.

## Natural-language calculator questions and operators

SumSay accepts a deterministic English calculator grammar around ordinary
SumSay source. It uses a bounded proximity matcher, not an LLM or an
arbitrary-prose interpreter: a recognized request is shown back as strict
source before it is evaluated.

```text
Please calculate the sum of 12 and 30, thanks!      # 42
what is the convertion for 1 kg into g?              # 1000 g
20 divied by 4                                       # 5
subtract 5 from 20                                   # 15
square root of 81                                    # 9
square root of 9 + cube root of 8                     # 5
(arcsin of 1) + (arctangent of 1) in deg              # 135 °
log base 2 of 8                                      # 3
increase 100 by 5%                                   # 105
20 is what percent of 50                             # 40%
convert 500 from mL to L                             # 0.5 L
show 255 in hexadecimal                              # 0xff
what time is it in Kolkata?                          # current Kolkata time
whay time                                            # current local time
wahs time in Kolkata                                 # current Kolkata time
what's tomorrow's date?                              # tomorrow's date
```

Question and imperative forms cover calculation, conversion, percentages,
functions, programmer math, display formats, and existing time/date syntax.
Common rewordings include `compute`, `solve`, `work out`, `give me the result
of`, `what does … equal`, `how many …`, `converted into`, and `from … to`.
The semantic phrase catalog includes sums/differences/products/quotients,
reversed actions such as `subtract X from Y`, roots, logs, powers,
exponentials, rounding, min/max, factorial, trig (including reciprocal,
inverse, and hyperbolic forms), logarithmic ratios, percentage change,
bitwise/shift phrases, and binary/hexadecimal/scientific display requests.

Case, question punctuation, documented courtesy wording, and bounded fuzzy
matching in closed request vocabulary are accepted. Up to two edit operations
across at most two wrapper words can recover query-shaped input such as
`whay time` or `wahs time`. Natural operators may also be repaired, but only
inside a validated contextual phrase: for example, `20 divied by 4` can become
`20 divided by 4`. Fixed heads of complete semantic phrases receive the same
bounded treatment, so `sume of 12 and 30` and `squre root of 81` work. SumSay
never corrects a number/value, unit, variable, label, time zone, place name,
or an operand inside a calculation; for example, `sume of 12 and foour` still
reports `foour` as an unknown identifier.

A strong, contiguous calculator query may be recovered from surrounding prose,
including terminal courtesy closings such as `thanks`, `thank you`, `thx`, or
`please`. The deterministic best candidate is evaluated and reported through
the interpretation: exact and existing one-edit recovery remain `exact` or
`high`, while new two-edit or broadly extracted forms are marked
`best_effort`. The interpretation records corrections and all discarded text through `ignored_preamble`,
`ignored_fragments`, and `ignored_suffix`. Unknown prose inside a parsed
operand, unit, identifier, or operator remains an error.

Inside strict expressions and notebook cells, contextual operator wording is
also accepted: `divided by`, `divide by`, `divide`, `over`, and `per`; `multiply
by`, `multiplied by`, `multiply`, `times`, and `mul`; `mod`/`modulo`; `raised
to` and `to the power of`; `bitwise and|or|xor`; `shift left|right by`; and
postfix `percent`/`percentage`, `squared`, and `cubed`. The symbols `/`, `÷`,
`*`, `·`, `×`, `^`, and `%` work too. `squared` and `cubed` bind tightly to the
preceding value, so `5 squared` is `25` and `(2 m) squared` is `4 m²`.
`per` is ordinary division, so `20 miles per gallon` and `10 per 2` work.
The word `to` remains a unit-conversion keyword except in the complete `to the
power of` phrase. ASCII `x` is deliberately not multiplication, and word
numbers remain unsupported.

Each top-level statement in a multiline request can be normalized independently:

```text
v = calculate 2 plus 2
what is v times 3?                     # 12
```

Single-statement results retain `input_interpretation` for compatibility.
Multiline results add ordered `input_interpretations`, with statement spans,
canonical source, rules, confidence, corrections, and ignored prose. Recovery
deterministically selects its best valid candidate and reports its confidence:
existing one-edit recovery is `high`, while two-edit or broadly extracted
recovery is `best_effort`; no valid candidate leaves the regular strict
diagnostic in place. Unknown prose such as `tell me a story about 1 pound`
remains an error.

## Reliable input and local reference

SumSay accepts the Unicode minus sign (`−`) as ordinary `-`, along with
unspaced grouped-thousands literals such as `1,000`, `100,000`, and
`1,234.5`. Decimal commas are not supported. A comma followed by a three-digit
group belongs to the number, so retain whitespace when separating three-digit
function arguments: `max(1,000, 200)`.

When a unit, call-position function, scoped binding, or place is likely
misspelled, SumSay returns up to three explicit, validated suggestions. A
client may load one, but the runtime never changes or evaluates user input
automatically. Numbers, operands, and arbitrary identifiers remain strict.

`calculator.reference` is a read-only MCP tool for local calculator help. It
returns the versioned function, operator, unit-family, SI-prefix, and place
reference used by the bundled Guide and by MCP clients. It performs no network
or database operation and deliberately does not enumerate every generated
unit spelling or TZDB zone.

## Lists, ranges, and statistics

Lists use ordinary bracket syntax and can be passed directly to collection
functions:

```text
count([1, 2, 3])
sum([1, 2, 3])
mean([1 m, 120 cm])
median([1, 4, 9, 16])
mode([1, 1, 2, 2, 3])
variance([1, 2, 3])
sample_stddev([1, 2, 3])
percentile([1, 2, 3, 4], 90)
min([1 m, 120 cm])
max(1 m, 120 cm)
```

`[ … ]` creates an ordered list. Nested lists are valid syntax, but this
increment's collection functions require exactly one *flat* list. `min` and
`max` retain their existing scalar variadic form and additionally accept one
list. `count`, `sum`, `mean` (also `avg` and `average`), `median`, `mode`,
`variance`, `stddev`, `sample_variance`, `sample_stddev`, and `percentile`
accept a list only.

All collection values must be one homogeneous numeric family (integers and
decimals may mix), or compatible non-affine linear quantities. Percentages,
logarithmic ratios, text, date/time values, durations, nested lists, affine
temperatures, and incompatible dimensions are rejected. For compatible
quantities, the first input's display unit is retained by `sum`, `mean`,
`median`, `mode`, `stddev`, `sample_stddev`, and `percentile`; `variance` and
`sample_variance` instead return a canonical squared dimension. This keeps
`mean([1 m, 120 cm])` readable while preserving dimension safety.

`sum([])` and `count([])` return the integer `0`; every other collection
statistic rejects an empty list. `mode` returns a sorted list of all tied,
repeated modes, and returns `[]` when no value repeats. `variance` and
`stddev` are population statistics. `sample_variance` and `sample_stddev`
use the `n - 1` denominator and require at least two values. `percentile`
uses the R-7 method with a percentile from `0` through `100`, inclusive. All
calculations remain deterministic decimal calculations; they do not use
floating-point shortcuts.

`range(start, end[, step])` creates an inclusive list of exact,
dimensionless integers, with a hard maximum of 1,024 values:

```text
range(1, 5)
range(5, 1)
range(0, 10, 2)
```

When omitted, `step` is `+1` or `-1` toward `end`. An explicit step must be
nonzero and point toward `end`. A step that does not land on `end` stops at
the last reachable value rather than appending the endpoint. There is no `..`
range operator in this profile.

## Calculator profile

This release uses the `sumsay-si-bipm-v1` profile and the
`si-bipm-2026-v5` catalog, based on the [BIPM SI Brochure, 9th edition,
version 4.01](https://www.bipm.org/en/publications/si-brochure). It includes
the seven SI base units, all 22 named SI derived units, all 24 SI prefixes
(including ronna/quetta and ronto/quecto), and the Table 8 units.

Expressions accept compound and Unicode unit syntax. A known unit expression
at the start of a conversion implies a magnitude of one, so these are valid:

```text
1 N·m in J
m/s to km/h
1 µm in nm
1 J/(mol K)
500 L to dL
dB to megabel
0.0000000001 millimeter into picometre
```

Use `*`, `·`, `times`, or `multiplied by` for multiplication; ASCII `x` is
not a multiplication operator (while `0x10` remains a hexadecimal literal).
Bare unit names remain identifiers outside this conversion shorthand, so
`(m) to cm` explicitly converts a variable named `m`.

`in`, `to`, `into`, and `as` are strict conversion connectors. `into` is not
only a natural-language wrapper: `1 hectare into metres squared` and `dB into
megabel` are ordinary calculator expressions. The short forms `m2`, `m3`,
`ft2`, and `km3` are accepted only in unit positions; `m2 = 3` remains a
normal variable binding.

SI symbols remain case-sensitive. In particular, `C` and `F` mean coulomb
and farad first. SumSay selects Celsius or Fahrenheit only when a conversion
or compatible `+`/`-` expression already establishes a temperature context;
for example, `20 C to °F` is a temperature conversion. Prefer `°C`/`°F`
(or `degC`/`degF`) whenever the expression should be unambiguous.

`L` and `l` both mean litre, and decimal prefixes work with litres—for
example, `500 L to dL` or `1 decilitre`. Logarithmic bel prefixes deliberately
use readable words: write `megabel` or `megabels`, not `Mbel`. `MB` remains
megabytes under the data policy below.

Full English SI-prefix words follow the supported base spellings and plurals,
so `millimeter`, `millimetre`, `picometer`, `picometre`, and their plural forms
resolve without adding separate entries for every prefix/unit combination.

Data units deliberately follow a data-first case policy: `b`, `kb`, and `gb`
are bits; `B`, `kB`/`KB`, `MB`, `GB`, and larger decimal forms are bytes; and
`KiB` through `QiB` are binary bytes. Thus `1 KiB in B` evaluates to `1024 B`.
The `barn` and `bel` remain available by name, while bare `b` and `B` are kept
for bit and byte input.

## Programmer math and numeric scales

Exact integer literals, including `0b`, `0o`, and `0x`, stay lossless through
bitwise arithmetic and radix formatting. Use `&`, `|`, `xor`, `<<`, and `>>`
with non-negative, dimensionless exact integers. Formatting is display-only:
the typed canonical value remains decimal.

```text
0xff & 0b1010 in hex  # 0xa
1 << 12               # 4096
255 in bin            # 0b11111111
5300 in sci           # 5.3e3
2k + 3M               # 3002000
```

The supported calculator scales are `k`/`thousand`, `M`/`million`, and
`billion`. They are deliberately case-sensitive where needed: `m` remains
metre, `K` remains kelvin, and `b`/`B` retain their data-unit meanings.
Fractional values, quantities, percentages, logarithmic ratios, negative
values, and excessive shift counts produce structured diagnostics rather than
being silently coerced to programmer integers.

## Everyday, customary, and CSS units

Alongside SI, SumSay includes deterministic everyday customary units such as
`acre`, `pint`, `quart`, `cup`, `tablespoon`, `teaspoon`, `mil`, `line`,
`hand`, `rod`, `chain`, and `furlong`. Square and cubic shorthand normalizes
into the ordinary compound-unit model. Postfix `squared` and `cubed` are also
available for values and unit targets:

```text
1 acre in square m
2 pint in L
20 square cm in square m
30 cubic inches in L
5 squared
2 cubed
2 metres squared
(2 m) squared
1 hectare into metres squared
```

`mL` and `ml` are interchangeable. In a direct conversion only, `oz`,
`ounce`, and `ounces` use the target dimension to select the everyday meaning
people expect: `1 ounce into g` uses the mass ounce, while `1 ounce into mL`
uses the US fluid ounce. The result makes the selected unit visible when needed
(`fl oz`). Use `imp fl oz` or `imperial fluid ounce` for the Imperial
fluid-ounce definition. SumSay does not infer a density, so outside a
conversion an ounce remains a mass and cannot be added to a volume.

The v5 catalog also recognizes practical forms already used in calculations:
`cc`, `grain`/`gr`, explicit `short ton`/`US ton` and `long ton`/`Imperial
ton`, `atm`, `psi`, `Torr`, `mmHg`, `Wh`/`kWh`, `cal`/`kcal`/`Cal`,
`Btu`/`BTU`, `lbf`/`pound force`, `hp`/`horsepower`, `turn`/`revolution`,
`gon`/`grad`, `rpm`, `g0`/`standard gravity`/`gee`, and `fps`. Common spelling
and plural aliases include `secs`, `mins`, `hrs`, `wks`, `amps`, `pts`, `qts`,
`gals`, `tbsps`, `tsps`, `metric ton`, `atomic mass unit`/`amu`,
`astronomical unit`/`AU`, `nautical mile`/`nmi`, `kn`, `kmph`, `micron`,
`ångström`, and `fluid oz`. Bare `ton` deliberately remains unsupported
because its US and Imperial meanings differ.

`px`, `pt`, and `em` are explicit local CSS-length units. Their defaults are
`96 ppi` and `1 em = 16 px`; a source can set request-local values before its
calculation:

```text
ppi = 192
em = 20 px
1.2 em in px
```

Those assignments are atomic and local to that evaluation flow. A
`calculator.evaluate` request begins with its supplied/default settings every
time; the `/ui` test bench never retains them. Notebook documents can carry
explicit settings in their revision so a later notebook evaluation can replay
the same CSS factors.

## Scientific math

SumSay provides deterministic, fixed-profile scientific functions. Canonical
calls use parentheses; `sqrt 81` remains a calculator compatibility shortcut.
Built-in names such as `sin` remain ordinary variables unless used in a call
position such as `sin(...)`.

Documented function-led English forms also work wherever an expression is
valid, not only as a complete query. For example, `arcsin of 1 + arctangent
of 1`, `max(arctangent of 1, arcsin of 1)`, and `square root of 9 + cube root
of 8` use the same precedence as their strict call equivalents. Use parentheses
to make a larger intended argument explicit, such as `arctangent of (1 + 1)`.

```text
sin(90 deg)     # 1
sec(60 deg)     # 2
cosec(30 deg)   # 2
cot(45 deg)     # 1
cosec(10/2 deg) # evaluates (10/2) as the angle in degrees
cos(pi / 2)     # 0
ln(e)           # 1
root(27, 3)     # 3
fact(5)         # 120
```

Available calls include `ln`, `log`, `log10`, `log2`, `exp`, `exp2`, `exp10`,
`sqrt`, `cbrt`, `root`, `pow`, `fact`/`factorial`, trigonometric and inverse
trigonometric functions (`sin`, `cos`, `tan`, `sec`, `cosec`/`csc`, and
`cot`), and `sinh`, `cosh`, and `tanh`. Plain trig inputs are radians;
explicit plane-angle quantities such as `90 deg` are converted using the fixed
radians profile. Inverse trig results are plane-angle quantities and can be
converted with `in deg`. For a one-argument direct trig call only, a final
angle unit applies to the complete parenthesized calculation, so
`cosec(10/2 deg)` is equivalent to `cosec((10/2) deg)`.

`pi` and `e` are mathematical constants. SumSay preserves exact π-multiple
evidence through supported arithmetic and angle conversions so standard-angle
results do not depend on comparing rounded decimal text. Logarithmic functions
are ordinary numeric math and remain distinct from the explicit `Np`, `bel`,
and `dB` logarithmic-ratio values.

## Dates, times, and places

The calculator supports concise, strict calendar language alongside the
advanced ISO functions. The local runtime captures one instant at the start of
each MCP request; the pure core then evaluates all short forms against that
same context. The bundled `/ui` has one source field and uses the runtime's
default time zone; write an explicit place in the expression when needed.

```text
today + 50 days        # calendar date arithmetic
now + 20 hours         # exact elapsed-time arithmetic
time in Kolkata        # the captured instant displayed in Asia/Kolkata
time in Shanghai       # derived from bundled Asia/Shanghai
New York time          # equivalent place-led form
today in Tokyo
30th Sept              # current year in the request's zone
13:00 16th August 2022
2:30 pm HKT in Berlin
```

`today`, `tomorrow`, `yesterday`, `now`, and `time` remain ordinary scoped
variables when a source assignment supplies the same spelling. Days, weeks,
months, and years attached directly to a date/time are calendar-relative, so
`now in New York + 1 day` preserves its local wall-clock time across DST;
`+ 24 hours` remains exactly 86,400 elapsed seconds.

Place names are offline and deterministic, not a geocoder or fuzzy search.
The compatibility catalog includes names such as Kolkata, New York, London,
Tokyo, Berlin, Hong Kong/HKT, and common unambiguous clock aliases. In addition,
SumSay derives a place spelling from a *unique* final component of an already
bundled canonical IANA zone, so `Shanghai` resolves to `Asia/Shanghai`. A name
whose tail matches more than one IANA identifier (such as `Buenos Aires`)
returns an ambiguity diagnostic rather than guessing. It does not infer cities
without their own IANA identifier or country-wide aliases; exact canonical IANA
names such as `Asia/Kolkata` always work. Unknown and intentionally ambiguous
names such as `IST` return structured diagnostics instead of a guess. Results
record the IANA database and place-alias catalog versions used for evaluation.

Date-time `display` values are deliberately concise and English-only, for
example `06 Aug 2026, 11:39 AM (Asia/Kolkata)`. They omit seconds and fractional
seconds for readability. The MCP `canonical` value remains the exact UTC RFC
3339 instant, while the typed value retains `unix_seconds`, `nanosecond`, and
the selected IANA `time_zone` for clients that need full precision.

For scripts that benefit from completely explicit data, strict double-quoted
JSON-style strings, canonical ISO forms, and exact IANA identifiers remain
available:

```text
date("2026-08-05")
fromunix(0, "UTC")
datetime("2026-08-05T12:00:00Z", "Asia/Kolkata")
in_timezone(datetime("2026-08-05T12:00:00Z", "UTC"), "Europe/Berlin")
```

`now()` (or `time()`) still reads only the explicitly resolved temporal context
for that MCP evaluation; it never reads the clock inside the pure calculation
core. Both calls accept an optional exact IANA zone. `datetime` accepts an RFC
3339 instant directly, or a local ISO datetime only when an explicit zone is
supplied. `to_timezone` is an alias for `in_timezone`.

## Percentages and scoped variables

SumSay supports calculator-style percentage phrases with ordinary numbers and
compatible unit quantities:

```text
20% of 10             # 2
5 percentage of 80    # 4
5% on 30              # 31.5
6% off 40             # 37.6
50 as a % of 100      # 50%
70 as a % on 20       # 250%
20 as a % off 70      # 71.428571...%
5% of what is 6 L     # 120 L
5% on what is 6 L     # 5.714285... L
5% off what is 6 L    # 6.315789... L
```

Comparison phrases return a typed percentage. Their values must be compatible,
and SumSay rejects affine temperatures, logarithmic ratios, and zero
denominators with structured diagnostics. `percent` and `percentage` are
contextual postfix spellings of `%`, so `5 percent`, `5 percentage`, and `5%`
are equivalent. Outside a postfix position, `percentage` remains an ordinary
identifier and can be assigned with `percentage = 5`.

Currency is intentionally absent until a live-provider integration is
designed. `$` literals, ISO currency codes such as `EUR`, crypto symbols,
exchange-rate lookups, stored rate snapshots, and rate-refresh jobs are all
unsupported. SumSay makes no network call for currency, crypto, or market
data.

One source request may contain ordered top-level statements, separated by
newlines or semicolons. Both `=` and the existing `:` syntax bind a name for
the rest of that request:

```text
v = 20
v2 = 5%
v times 7 - v2
v + 10
```

The final statement supplies the result and the final values for assigned
names appear in `bindings`. A failed statement fails the full source evaluation
and exposes no partial bindings. `prev`, `ans`, and `_` refer to the
preceding successful statement, or to the prior result supplied by the
invoking notebook context before the first statement. `calculator.evaluate`
and the bundled `/ui` tester remain stateless between requests; pass canonical
values through the existing `variables` field when an MCP client needs input
variables. Notebook evaluation starts fresh, flows bindings through its
ordered cells, and never shares bindings with another notebook.

Evaluation output uses `typed_value_version: 7`. Version 7 adds typed list
values while retaining the serde defaults for earlier numeric, unit,
logarithmic-display, semantic-dimension, exact-math, text, date, datetime,
and duration payloads. Persisted notebooks using the former `numi-core-v1` profile
are intentionally readable but cannot be resumed or evaluated by this
incompatible engine; export or migrate their source into a new
`sumsay-si-bipm-v1` session.

Use a different state directory or port when needed:

```powershell
cargo run --release -p sumsay-runtime -- --data-dir D:\SumSayState serve --port 4318
```

Create a consistent SQLite export with the operator command (run it after the
runtime has stopped so it can acquire the single-instance lock):

```powershell
cargo run --release -p sumsay-runtime -- backup
```
