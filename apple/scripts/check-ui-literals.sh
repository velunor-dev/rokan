#!/bin/bash
# Checks Swift views for hard-coded styles and layout sizes. Components owns shared primitives.
# Layout metrics belong in theme.rs. Include terminal controls even though rendering lives in
# RokanTerminal. Allow zero and one in frames and padding for collapsed space and hairlines.
# Failure messages use ErrorText. The rule matches the name of the value in an alert-colored Text, so it does not see
# fixed messages or neutral names. A Text kept in a variable to be joined with + is exempt.
set -euo pipefail
cd "$(dirname "$0")/../.."
views=apple/RokanKit/Sources/RokanViews
find "$views" -path "$views/Components" -prune -o -name '*.swift' -exec perl -0777 -ne '
    my $number = qr/[+-]?\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?/;
    my $group = qr/(?<group>\((?:[^()]++|(?&group))*\))/;
    s{^\h*//.*$}{}mg;
    s{"(?:\\.|[^"\\\n])*"}{""}g;
    my $report = sub {
        my ($at, $what) = @_;
        my $line = 1 + (substr($_, 0, $at) =~ tr/\n//);
        $what =~ s/\s+/ /g;
        print "$ARGV:$line: $what\n";
        $failed = 1;
    };
    while (/\bColor\s*\(\s*red\s*:|(?:\bcornerRadius\s*:|\.font\s*\(\s*\.system\s*\(\s*size\s*:)\s*$number(?!\s*\*|[\d.])/g) {
        $report->($-[0], $&);
    }
    while (/\.(frame|padding)\s*($group)/g) {
        my ($kind, $args, $start) = ($1, substr($2, 1, -1), $-[2] + 1);
        $args =~ s/$group/" " x length($&)/ge;
        my $label = $kind eq "frame" ? qr/(?:width|height|(?:min|max)(?:Width|Height))\s*:/ : qr/(?:(?:\.\w+|\[[^]]+\])\s*,)?/;
        while ($args =~ /(?:^|,)\s*($label\s*($number))(?=\s*(?:,|$))/g) {
            my ($arg, $value, $at) = ($1, $2, $-[1]);
            next if $value =~ /^[01](?:\.0+)?$/;
            $report->($start + $at, ".$kind($arg)");
        }
    }
    while (/(?<!= )\bText\s*($group)((?:\s*\.\w+\s*(?&group)?)*)/g) {
        my ($value, $style, $at) = ($1, $3, $-[0]);
        next unless $value =~ /(?:error|failure|problem|refused|reason|message)\b/i && $style =~ /\.(?:status|text)Alert\b/;
        $report->($at, "Text$value: use ErrorText");
    }
    END { exit 1 if $failed }
' {} +
