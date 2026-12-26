# The offline repo contains signed distribution packages and one local release
# of the same nginx binary, built only to exercise the real upgrade transaction.
# The x86 emulator cannot apply the pacman download syscall filter.
FROM archlinux:latest
ENV container=docker
RUN pacman --disable-sandbox -Syu --needed --noconfirm systemd openssh iproute2 \
    && mkdir -p /srv/repo /srv/next \
    && pacman --disable-sandbox -Sw --noconfirm --cachedir /srv/repo nginx fail2ban python-systemd nftables ufw \
    && rm -f /var/cache/pacman/pkg/* \
    && repo-add /srv/repo/localrepo.db.tar.gz /srv/repo/*.pkg.tar.zst
RUN <<'SH'
set -eu
mkdir /tmp/bump
cd /tmp/bump
bsdtar -xf /srv/repo/nginx-*.pkg.tar.zst
sed -i '/^pkgver = /s/$/.1/' .PKGINFO
version=$(sed -n 's/^pkgver = //p' .PKGINFO)
echo "$version" > /srv/next/version
bsdtar --zstd -cf "/srv/next/nginx-$version-x86_64.pkg.tar.zst" .[A-Z]* *
cd /
rm -rf /tmp/bump /var/lib/pacman/sync/*
printf '%s\n' '[options]' 'Architecture = auto' 'DisableSandbox' 'SigLevel = Optional' '[localrepo]' 'Server = file:///srv/repo' > /etc/pacman.conf
pacman -Sy
SH
CMD ["sleep", "infinity"]
