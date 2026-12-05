# vrperf v1.44.0 (2026-12-05)

- Give the watch CPU frame-time heading and in-budget value the existing CPU graph blue; give the GPU heading and in-budget value a new cyan to distinguish it from healthy green.
- Use blue and cyan for the lower-row CPU/GPU headings too. Keep lower-row utilisation and temperature readings, and other watch measurements, on their existing status colours.
- Match the watch graph lines to these identifiers. CPU segments above budget stay amber and GPU segments above budget stay orange. Frame-time values above twice budget remain red; headings stay blue/cyan.
- Preserve HEAD display colours, watch size, readability, warning thresholds and saved calibration settings.
- See the [full release history](https://github.com/GREYBE4RD/vrperf/blob/main/CHANGELOG.md).
