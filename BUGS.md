# Potential bugs

## C remote glob order

The C client’s `echo *.txt` output can place a sorted set of matches in an
irregular order. In the 500-file contract case, it prints items 0448 through
0499, then `readme.txt`, followed by items 0192 through 0447, 0064 through
0191, and 0000 through 0063. Running the case without SIGINT produces the same
order. The C `ls` output lists the same resources in sorted order.

This appears to be a C remote-glob ordering bug. The contract should check that
the same names are returned without requiring a particular order.

## Weak ETags during editing

The C client copies an ETag into `If-Match` without checking whether it is weak.
HTTP `If-Match` uses strong comparison, so a server that returns a weak ETag
will reject the edited file upload. The Rust port keeps the same behavior. A
safe fallback needs another concurrency validator. Omitting `If-Match` could
overwrite concurrent changes.
