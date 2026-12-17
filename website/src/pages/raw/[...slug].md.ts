import type { APIRoute, GetStaticPaths } from 'astro';
import { getCollection } from 'astro:content';

export const getStaticPaths = (async () => {
  const docs = await getCollection('docs');

  return docs.map(({ id, body, data }) => ({
    params: { slug: id || 'index' },
    props: { body, title: data.title },
  }));
}) satisfies GetStaticPaths;

export const GET: APIRoute = ({ props }) =>
  new Response(`# ${props.title}\n\n${(props.body ?? '').replace(/\]\(\/(?!\/)/g, `](${import.meta.env.BASE_URL.replace(/\/+$/, '')}/`)}`, {
    headers: { 'Content-Type': 'text/markdown; charset=utf-8' },
  });
