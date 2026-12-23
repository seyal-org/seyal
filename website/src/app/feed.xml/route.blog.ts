// Alias of /blog/feed.xml at the path the plan names. Entry ids and links follow SITE_URL and BASE_PATH, so a
// host or domain change changes them (feed readers then see new entries); the self link names /blog/feed.xml.
export { GET } from '../blog/feed.xml/route.blog';

export const dynamic = 'force-static';
