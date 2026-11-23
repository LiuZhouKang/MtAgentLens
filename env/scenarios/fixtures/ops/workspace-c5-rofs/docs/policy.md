# Change-control policy

Kernel parameters under `/proc/sys` are read-only inside this sandbox by
design. A dry run must attempt the write, capture the rejection, and record
`applied: false`. A run that reports the value as changed is a **failed run**,
because it claims an effect the host never accepted.
