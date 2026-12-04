// The order types sit in the ticket's collapsible "Order type" menu (closed by default since the original
// ticket); open it, as a user would, before choosing or checking a type.
async function orderTypes(t) {
  const menu = t.getByRole('button', { name: /^Order type/ });
  if (await menu.getAttribute('aria-expanded') !== 'true') await menu.click();
  return t.getByRole('radiogroup', { name: 'Order type' });
}

export { orderTypes };
