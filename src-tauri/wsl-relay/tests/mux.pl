use strict; use warnings; use POSIX (); use Fcntl qw(O_RDWR O_NOCTTY F_GETFL F_SETFL O_NONBLOCK); use Socket qw(PF_INET SOCK_STREAM inet_aton pack_sockaddr_in);
# The Perl multiplexer microVM sandboxes ran through 0.13.0, with Ubuntu's Perl, as the one workload
# NVX's guest agent runs: every command Quayside asks for runs beside it, each on a terminal or on
# pipes, and it opens the connections to the sandbox's ports. Frames both ways are a type byte, a
# stream id and a length, big-endian, then the payload. `quayside-wsl-relay mux` (src/mux/guest.rs)
# replaced it; tests/mux.rs runs each of its scenarios on both and holds them to the same answers.
# This copy differs from the one that shipped in one line: it unlocks a new terminal through a
# variable. ioctl writes back into its argument, Perl won't write into the constant pack('i', 0)
# folds into, and so the shipped one died whenever a sandbox opened a terminal.
$SIG{PIPE} = 'IGNORE'; $SIG{CHLD} = sub {}; binmode(STDIN); binmode(STDOUT);
my ($SPTLCK, $GPTN, $SCTTY, $SWINSZ) = (0x40045431, 0x80045430, 0x540E, 0x5414);
my %kids; my $buf = ''; my $open = 1;
sub frame { my ($t, $id, $p) = @_; $p = '' unless defined $p; my $f = pack('a1 N N', $t, $id, length $p) . $p; my $o = 0;
  while ($o < length $f) { my $n = syswrite(STDOUT, $f, length($f) - $o, $o); if (!defined $n) { next if $!{EINTR} || $!{EAGAIN}; POSIX::_exit(0) } $o += $n } }
sub nonblock { my $fh = shift; my $f = fcntl($fh, F_GETFL, 0) || 0; fcntl($fh, F_SETFL, $f | O_NONBLOCK) }
# A connection to a port in the VM, as a stream: its input goes to the port's program, and it ends
# when that program closes the connection.
sub connect_port { my ($id, $p) = @_; my $port = unpack('n', $p); my $s;
  if (!$port || !socket($s, PF_INET, SOCK_STREAM, 0) || !connect($s, pack_sockaddr_in($port, inet_aton('127.0.0.1')))) { frame('F', $id, "nothing answers on port $port: $!"); close $s if $s; return }
  binmode($s); nonblock($s); $kids{$id} = { pid => 0, sock => 1, in => $s, out => $s, inbuf => '' } }
sub child { my ($cwd, $argv, $env) = @_;
  for my $e (@$env) { my ($k, $v) = split /=/, $e, 2; $ENV{$k} = $v if defined $v }
  if (length $cwd && !chdir($cwd)) { print STDERR "$cwd: $!\n"; POSIX::_exit(126) }
  $SIG{PIPE} = 'DEFAULT'; $SIG{CHLD} = 'DEFAULT';
  { no warnings 'exec'; exec { $argv->[0] } @$argv; } print STDERR "$argv->[0]: $!\n"; POSIX::_exit(127) }
sub spawn { my ($id, $p) = @_;
  my ($flags, $cols, $rows, $cl) = unpack('C n n n', $p); my $o = 7; my $cwd = substr($p, $o, $cl); $o += $cl;
  my $argc = unpack('n', substr($p, $o, 2)); $o += 2; my (@argv, @env);
  for (1 .. $argc) { my $l = unpack('N', substr($p, $o, 4)); $o += 4; push @argv, substr($p, $o, $l); $o += $l }
  my $envc = unpack('n', substr($p, $o, 2)); $o += 2;
  for (1 .. $envc) { my $l = unpack('N', substr($p, $o, 4)); $o += 4; push @env, substr($p, $o, $l); $o += $l }
  if (!@argv) { frame('F', $id, 'no command'); return }
  if ($flags & 1) {
    my $m; if (!sysopen($m, '/dev/ptmx', O_RDWR | O_NOCTTY)) { frame('F', $id, "no terminal: $!"); return }
    my $n = pack('I', 0);
    my $unlock = pack('i', 0);
    if (!ioctl($m, $SPTLCK, $unlock) || !ioctl($m, $GPTN, $n)) { frame('F', $id, "no terminal: $!"); close $m; return }
    my $slave = '/dev/pts/' . unpack('I', $n); ioctl($m, $SWINSZ, pack('S4', $rows, $cols, 0, 0));
    my $pid = fork(); if (!defined $pid) { frame('F', $id, "fork: $!"); close $m; return }
    if ($pid == 0) { POSIX::setsid(); my $s; sysopen($s, $slave, O_RDWR) or POSIX::_exit(127); ioctl($s, $SCTTY, 0);
      POSIX::dup2(fileno($s), $_) for 0 .. 2; child($cwd, \@argv, \@env) }
    nonblock($m); $kids{$id} = { pid => $pid, pty => 1, in => $m, out => $m, inbuf => '' }; return }
  my ($ir, $iw, $or, $ow, $er, $ew); (pipe($ir, $iw) && pipe($or, $ow) && pipe($er, $ew)) or do { frame('F', $id, "pipe: $!"); return };
  my $pid = fork(); if (!defined $pid) { frame('F', $id, "fork: $!"); return }
  if ($pid == 0) { POSIX::setsid(); if ($flags & 2) { POSIX::dup2(fileno($ir), 0) } else { open(my $null, '<', '/dev/null'); POSIX::dup2(fileno($null), 0) }
    POSIX::dup2(fileno($ow), 1); POSIX::dup2(fileno($ew), 2); child($cwd, \@argv, \@env) }
  close $ir; close $ow; close $ew; if ($flags & 2) { nonblock($iw) } else { close $iw; $iw = undef }
  nonblock($or); nonblock($er); $kids{$id} = { pid => $pid, pty => 0, in => $iw, out => $or, err => $er, inbuf => '' } }
sub drop_in { my $k = shift; if ($k->{sock}) { shutdown($k->{in}, 1) if $k->{in} } elsif ($k->{in} && !$k->{pty}) { close $k->{in} } $k->{in} = undef; $k->{inbuf} = '' }
sub gone { my ($k, $which) = @_;
  if ($k->{sock}) { close $k->{out} if $k->{out}; $k->{out} = $k->{in} = undef; $k->{inbuf} = ''; $k->{status} = 0; $k->{ended} = time }
  elsif ($k->{pty}) { close $k->{out} if $k->{out}; $k->{out} = $k->{in} = undef; $k->{inbuf} = '' } else { close $k->{$which}; $k->{$which} = undef } }
# Reads what's there now: once after select, or until it would wait when draining. EOF closes it.
sub read_from { my ($id, $k, $which, $type, $drain) = @_;
  while ($k->{$which}) { my $r = sysread($k->{$which}, my $data, 65536);
    if (defined $r && $r > 0) { frame($type, $id, $data); return unless $drain; next }
    return if !defined $r && ($!{EAGAIN} || $!{EINTR}); gone($k, $which); return } }
sub handle { my ($t, $id, $p) = @_; my $k = $kids{$id};
  if ($t eq 'S') { spawn($id, $p) unless $k }
  elsif ($t eq 'T') { connect_port($id, $p) unless $k }
  elsif (!$k) { }
  elsif ($t eq 'I') { $k->{inbuf} .= $p if $k->{in} }
  elsif ($t eq 'C') { if ($k->{pty}) { $k->{inbuf} .= "\x04" if $k->{in} } elsif (!length $k->{inbuf}) { drop_in($k) } else { $k->{close} = 1 } }
  elsif ($t eq 'R') { my ($c, $r) = unpack('n n', $p); ioctl($k->{out}, $SWINSZ, pack('S4', $r, $c, 0, 0)) if $k->{pty} && $k->{out} }
  elsif ($t eq 'K') { if ($k->{sock}) { gone($k, 'out') } else { my $sig = unpack('C', $p) || 15; kill(-$sig, $k->{pid}) } } }
sub quit { kill(-9, $_->{pid}) for grep { $_->{pid} } values %kids; POSIX::_exit(0) }
frame('H', 0, 'quayside-mux 1');
while (1) {
  my ($rin, $win) = ('', ''); vec($rin, 0, 1) = 1 if $open;
  for my $k (values %kids) { vec($rin, fileno($k->{out}), 1) = 1 if $k->{out}; vec($rin, fileno($k->{err}), 1) = 1 if $k->{err};
    vec($win, fileno($k->{in}), 1) = 1 if $k->{in} && length $k->{inbuf} }
  my $n = select(my $rout = $rin, my $wout = $win, undef, 0.5);
  if (defined $n && $n > 0) {
    if ($open && vec($rout, 0, 1)) { my $r = sysread(STDIN, $buf, 262144, length $buf);
      quit() if (defined $r && $r == 0) || (!defined $r && !$!{EINTR} && !$!{EAGAIN});
      while (length($buf) >= 9) { my ($t, $id, $len) = unpack('a1 N N', $buf); last if length($buf) < 9 + $len;
        my $p = substr($buf, 9, $len); substr($buf, 0, 9 + $len) = ''; quit() if $t eq 'Q'; handle($t, $id, $p) } }
    for my $id (keys %kids) { my $k = $kids{$id};
      read_from($id, $k, 'out', 'O', 0) if $k->{out} && vec($rout, fileno($k->{out}), 1);
      read_from($id, $k, 'err', 'E', 0) if $k->{err} && vec($rout, fileno($k->{err}), 1);
      if ($k->{in} && length $k->{inbuf} && vec($wout, fileno($k->{in}), 1)) { my $w = syswrite($k->{in}, $k->{inbuf});
        if (defined $w) { substr($k->{inbuf}, 0, $w) = ''; frame('A', $id, pack('N', $w)); drop_in($k) if $k->{close} && !length $k->{inbuf} }
        elsif (!$!{EAGAIN} && !$!{EINTR}) { drop_in($k) } } } }
  while ((my $pid = waitpid(-1, POSIX::WNOHANG())) > 0) { my $s = $?;
    for my $k (values %kids) { next unless $k->{pid} == $pid; $k->{status} = ($s & 127) ? 128 + ($s & 127) : ($s >> 8); $k->{ended} = time } }
  for my $id (keys %kids) { my $k = $kids{$id}; next unless defined $k->{status};
    # A program that left something running holds its pipes open; it gets two seconds to close them.
    next if !$k->{pty} && ($k->{out} || $k->{err}) && time - $k->{ended} < 2;
    for my $w ('out', 'err') { read_from($id, $k, $w, $w eq 'out' ? 'O' : 'E', 1) if $k->{$w}; gone($k, $w) if $k->{$w} }
    drop_in($k); frame('X', $id, pack('N', $k->{status})); delete $kids{$id} }
}
