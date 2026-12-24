# Conventions

- New tools, daemons and hardware bridges are written in Rust where it makes sense.
- Changes to existing projects (kernel, Mir, Lomiri, libhybris and so on) stay in that project's language so they can go upstream.
- Short build and glue scripts may stay in shell.
- A feature is marked working only after a recorded test on the phone.
