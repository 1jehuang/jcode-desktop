"""Refresh reviewed embeds for the verified live Desktop release. Never post."""
import os
import sys

import discord_gallery_message as gallery
import post_discord_release as posts


def refresh(*, repository, token, webhook_url, tag=''):
    if repository != posts.SOURCE_REPOSITORY or (tag and not posts.STABLE_TAG.fullmatch(tag)):
        raise ValueError('Expected the canonical repository and a stable Desktop tag')
    live = posts.request_json(f'{posts.WEBSITE}/latest.json')
    tag = tag or live['tag_name']
    if (not posts.STABLE_TAG.fullmatch(tag) or tag != live['tag_name']
            or live.get('draft') is not False or live.get('prerelease') is not False):
        raise ValueError('Expected the live stable release')

    def read_source():
        source = posts.fetch_release(repository=repository, tag=tag, token=token)
        posts.validate_release(source, repository, tag)
        body = source.get('body') or ''
        delivery = gallery.read_receipt(body, 'desktop', tag)
        if delivery and body.splitlines().count(posts.announcement_marker(tag)) != 1:
            raise ValueError('Expected one acknowledged Discord delivery')
        return source['id'], delivery

    source_id, delivery = read_source()
    if not delivery:
        return False
    embeds = posts.release_embeds('desktop', tag.removeprefix('desktop-'))
    heading = f"## Jcode Desktop {tag.removeprefix('desktop-v')}\n"
    link = f'Public binaries: <https://github.com/{posts.PUBLIC_REPOSITORY}/releases/tag/{tag}>'

    def verify_before_edit():
        # Reuse all initial publication checks, including immutable manifests and
        # package hashes, but don't fetch packages for missing/unchanged cards.
        if posts.verify_publication(tag) is None or read_source() != (source_id, delivery):
            raise ValueError('Release changed during verification')

    return gallery.refresh_message(webhook_url=webhook_url, delivery=delivery, embeds=embeds,
                                   matches=lambda text: text.startswith(heading) and text.endswith(link),
                                   before_edit=verify_before_edit)


if __name__ == '__main__':
    try:
        changed = refresh(repository=os.environ['GITHUB_REPOSITORY'], token=os.environ['GH_TOKEN'],
                          webhook_url=os.environ['DISCORD_RELEASE_WEBHOOK'], tag=os.getenv('RELEASE_TAG', ''))
        print('Updated Discord comparison gallery.' if changed else 'No gallery update needed.')
    except Exception as error:
        # Transport exceptions may contain the private webhook URL.
        print(f'Gallery refresh failed ({type(error).__name__}). No new messages posted.', file=sys.stderr)
        sys.exit(1)
