# The SSH server the tunnel tests go through (scripts/test-sshd.sh starts it).
FROM alpine:3.21
RUN apk add --no-cache openssh-server && adduser -D -s /sbin/nologin cobalt && echo 'cobalt:tunnel-pw' | chpasswd
RUN printf '%s\n' 'Port 22' 'HostKey /etc/ssh/ssh_host_ed25519_key' 'HostKey /etc/ssh/ssh_host_rsa_key' \
  'PermitRootLogin no' 'PasswordAuthentication yes' 'KbdInteractiveAuthentication no' 'AllowTcpForwarding yes' \
  'PermitOpen host.docker.internal:1433 host.docker.internal:5433 host.docker.internal:9' \
  'AuthorizedKeysFile /keys/authorized_keys' 'StrictModes no' 'MaxStartups 50:30:100' \
  'PerSourcePenalties no' > /etc/ssh/sshd_config
CMD ["/bin/sh", "-c", "ssh-keygen -A && exec /usr/sbin/sshd -D -e"]
